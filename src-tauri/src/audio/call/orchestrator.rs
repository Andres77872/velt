use super::{
    asr::{AsrBridgeEvent, AsrCtrl, AsrInputMsg, run_asr_transport},
    tts::{TtsFeed, TtsTaskEvent, spawn_live_tts_task},
};
use crate::audio::{AudioService, speaker::SpeakerHandle, state::set_call_listening};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use velt_core::{
    audio::{
        VOICE_IDLE_TIMEOUT, VOICE_MAX_SESSION, VoiceEvent, VoiceInputMode, VoiceMode, VoicePhase,
        VoiceSnapshot, filter, fish,
    },
    locale::Message,
    session::{Ask, TurnLifecycle},
};

pub(super) fn should_block_asr_interrupt(
    barge_in: bool,
    speaker_playing: bool,
    has_active_turn: bool,
    has_active_tts: bool,
    ignore_asr_until: Option<Instant>,
    now: Instant,
) -> bool {
    if barge_in {
        return false;
    }
    speaker_playing
        || has_active_turn
        || has_active_tts
        || ignore_asr_until.is_some_and(|until| now < until)
}

impl AudioService {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_call_orchestrator(
        self: Arc<Self>,
        handle: AppHandle,
        profile_id: String,
        key: String,
        barge_in: bool,
        initial_mode: VoiceInputMode,
        asr_ws: fish::FishWsStream,
        asr_input_rx: mpsc::Receiver<AsrInputMsg>,
        mode_rx: watch::Receiver<(u64, VoiceInputMode)>,
        mut interrupt_rx: mpsc::Receiver<()>,
        speaker: Arc<SpeakerHandle>,
        assistant_busy: Arc<AtomicBool>,
        asr_turn_open: Arc<AtomicBool>,
        cancel: CancellationToken,
    ) {
        let (asr_ctrl_tx, asr_ctrl_rx) = mpsc::channel::<AsrCtrl>(32);
        let (asr_event_tx, mut asr_event_rx) = mpsc::channel::<AsrBridgeEvent>(64);
        let (tts_done_tx, mut tts_done_rx) = mpsc::unbounded_channel::<TtsTaskEvent>();

        // Dedicated reconnectable ASR transport supervisor: owns Fish ASR WS, preserves FIFO
        // audio->finalize ordering, filters stale epochs, and swaps WS cleanly on Auto <-> PTT toggle.
        let asr_transport = tokio::spawn(run_asr_transport(
            key.clone(),
            initial_mode,
            asr_ws,
            asr_input_rx,
            asr_ctrl_rx,
            mode_rx,
            asr_event_tx,
            cancel.clone(),
        ));

        let mut lifecycle_rx = self.assistant.subscribe_lifecycle();
        let mut active_turn_id: Option<String> = None;
        let mut active_tts_tx: Option<mpsc::UnboundedSender<TtsFeed>> = None;
        let mut active_tts_cancel: Option<CancellationToken> = None;
        let mut active_tts_gen: Option<u64> = None;
        let mut next_tts_gen = 0u64;
        let mut tts_failed_for_turn = false;
        let mut lagged_turn = false;
        let mut streamed_any_delta = false;
        let mut speech_filter = filter::StreamSpeechFilter::new(
            self.assistant.config.language(),
            self.assistant.config.audio_settings().expressive_cues,
        );

        let session_start = Instant::now();
        let mut last_activity = Instant::now();
        let mut ignore_asr_until: Option<Instant> = None;
        let mut idle_tick = tokio::time::interval(Duration::from_secs(5));
        let mut exit_error: Option<Message> = None;

        let cancel_tts = |tts_tx: &mut Option<mpsc::UnboundedSender<TtsFeed>>,
                          tts_cancel: &mut Option<CancellationToken>,
                          tts_gen: &mut Option<u64>,
                          spk: &Arc<SpeakerHandle>,
                          asr_ctrl: &mpsc::Sender<AsrCtrl>| {
            *tts_gen = None;
            if let Some(tok) = tts_cancel.take() {
                tok.cancel();
            }
            tts_tx.take();
            spk.interrupt();
            let _ = asr_ctrl.try_send(AsrCtrl::AgentSpeaking(false));
        };

        let finish_turn_speech = |service: &Arc<AudioService>,
                                  handle: &AppHandle,
                                  key: &str,
                                  speaker: &Arc<SpeakerHandle>,
                                  asr_ctrl_tx: &mpsc::Sender<AsrCtrl>,
                                  tts_done_tx: &mpsc::UnboundedSender<TtsTaskEvent>,
                                  cancel: &CancellationToken,
                                  active_tts_tx: &mut Option<mpsc::UnboundedSender<TtsFeed>>,
                                  active_tts_cancel: &mut Option<CancellationToken>,
                                  active_tts_gen: &mut Option<u64>,
                                  next_tts_gen: &mut u64,
                                  tts_failed_for_turn: bool,
                                  streamed_any_delta: bool,
                                  lagged_turn: bool,
                                  speech_filter: &mut filter::StreamSpeechFilter,
                                  answer: &str| {
            let turn_settings = service.assistant.config.audio_settings();
            let tail = if streamed_any_delta && !lagged_turn {
                speech_filter.finish()
            } else {
                // ISS-15 (non-streaming / OpenRouter retry) or lagged turn fallback
                let prepared = filter::prepare_read_aloud(
                    answer,
                    service.assistant.config.language(),
                    turn_settings.expressive_cues,
                );
                if prepared.is_empty() {
                    vec![]
                } else {
                    vec![(prepared, true)]
                }
            };

            if tts_failed_for_turn {
                active_tts_tx.take();
                service.update_state(handle, set_call_listening);
                return;
            }

            if !tail.is_empty() && active_tts_tx.is_none() {
                *next_tts_gen = next_tts_gen.wrapping_add(1);
                let gen_id = *next_tts_gen;
                let (tx, tok) = spawn_live_tts_task(
                    service.clone(),
                    handle.clone(),
                    key.to_owned(),
                    turn_settings,
                    speaker.clone(),
                    asr_ctrl_tx.clone(),
                    tts_done_tx.clone(),
                    gen_id,
                    cancel.child_token(),
                );
                *active_tts_tx = Some(tx);
                *active_tts_cancel = Some(tok);
                *active_tts_gen = Some(gen_id);
            }

            if let Some(tx) = active_tts_tx.take() {
                let mut sent_ok = true;
                for (piece, flush) in tail {
                    if tx.send(TtsFeed::Text { text: piece, flush }).is_err() {
                        sent_ok = false;
                        break;
                    }
                }
                if sent_ok && tx.send(TtsFeed::Finish).is_err() {
                    sent_ok = false;
                }
                if !sent_ok {
                    *active_tts_gen = None;
                    *active_tts_cancel = None;
                    service.update_state(handle, set_call_listening);
                }
            } else {
                service.update_state(handle, set_call_listening);
            }
        };

        loop {
            assistant_busy.store(
                active_turn_id.is_some() || active_tts_gen.is_some(),
                Ordering::Release,
            );
            tokio::select! {
                _ = cancel.cancelled() => break,

                _ = idle_tick.tick() => {
                    if session_start.elapsed() >= VOICE_MAX_SESSION {
                        exit_error = Some(Message::new("error.audio_session_limit"));
                        break;
                    }
                    if active_turn_id.is_none()
                        && active_tts_gen.is_none()
                        && !speaker.is_playing()
                        && last_activity.elapsed() >= VOICE_IDLE_TIMEOUT
                    {
                        exit_error = Some(Message::new("error.audio_idle_timeout"));
                        break;
                    }
                }

                Some(_) = interrupt_rx.recv() => {
                    last_activity = Instant::now();
                    ignore_asr_until = None;
                    cancel_tts(
                        &mut active_tts_tx,
                        &mut active_tts_cancel,
                        &mut active_tts_gen,
                        &speaker,
                        &asr_ctrl_tx,
                    );
                    if active_turn_id.take().is_some() {
                        self.assistant.stop();
                    }
                    tts_failed_for_turn = false;
                    lagged_turn = false;
                    self.update_state(&handle, |snap| {
                        set_call_listening(snap);
                        snap.error = None;
                    });
                }

                Some(tts_ev) = tts_done_rx.recv() => {
                    let TtsTaskEvent::Finished {
                        gen_id,
                        error,
                        speaker_failed,
                    } = tts_ev;
                    if active_tts_gen != Some(gen_id) {
                        continue;
                    }
                    active_tts_gen = None;
                    active_tts_tx = None;
                    active_tts_cancel = None;
                    if speaker_failed {
                        exit_error = Some(Message::new("error.audio_device"));
                        break;
                    }
                    if !barge_in && active_turn_id.is_none() {
                        ignore_asr_until = Some(Instant::now() + Duration::from_millis(300));
                    }
                    if let Some(err) = error {
                        tts_failed_for_turn = true;
                        let turn_done = active_turn_id.is_none();
                        self.update_state(&handle, |snap| {
                            if snap.mode == VoiceMode::Call {
                                snap.error = Some(err);
                                if turn_done || snap.phase == VoicePhase::Speaking {
                                    set_call_listening(snap);
                                }
                            }
                        });
                    } else if active_turn_id.is_none() {
                        self.update_state(&handle, set_call_listening);
                    }
                }

                bridge_ev = asr_event_rx.recv() => {
                    let Some(bridge_ev) = bridge_ev else {
                        if !cancel.is_cancelled() {
                            exit_error = Some(Message::new("error.stream_interrupted"));
                        }
                        break;
                    };
                    let ev = match bridge_ev {
                        AsrBridgeEvent::Fatal(err_msg) => {
                            if !cancel.is_cancelled() {
                                exit_error = Some(err_msg);
                            }
                            break;
                        }
                        AsrBridgeEvent::Event(ev) => ev,
                    };
                    // Track Fish's turn state before any filtering below, so the capture DSP
                    // keeps streaming trailing audio until Fish has actually closed the turn.
                    match &ev {
                        fish::AsrRealtimeEvent::SpeechStart
                        | fish::AsrRealtimeEvent::UserTurnTaken
                        | fish::AsrRealtimeEvent::Draft { .. }
                        | fish::AsrRealtimeEvent::EagerEndOfTurn { .. }
                        | fish::AsrRealtimeEvent::TurnResumed => {
                            asr_turn_open.store(true, Ordering::Release);
                        }
                        fish::AsrRealtimeEvent::Committed { .. } => {
                            asr_turn_open.store(false, Ordering::Release);
                        }
                        _ => {}
                    }
                    let block_asr_interrupt = should_block_asr_interrupt(
                        barge_in,
                        speaker.is_playing(),
                        active_turn_id.is_some(),
                        active_tts_gen.is_some(),
                        ignore_asr_until,
                        Instant::now(),
                    );
                    match ev {
                        fish::AsrRealtimeEvent::SpeechStart if !block_asr_interrupt => {
                            last_activity = Instant::now();
                        }
                        fish::AsrRealtimeEvent::UserTurnTaken => {
                            if !block_asr_interrupt {
                                last_activity = Instant::now();
                            }
                            if barge_in
                                && (speaker.is_playing()
                                    || active_turn_id.is_some()
                                    || active_tts_gen.is_some())
                            {
                                cancel_tts(
                                    &mut active_tts_tx,
                                    &mut active_tts_cancel,
                                    &mut active_tts_gen,
                                    &speaker,
                                    &asr_ctrl_tx,
                                );
                                if active_turn_id.take().is_some() {
                                    self.assistant.stop();
                                }
                                tts_failed_for_turn = false;
                                lagged_turn = false;
                                self.update_state(&handle, |snap| {
                                    set_call_listening(snap);
                                    snap.error = None;
                                });
                            }
                        }
                        fish::AsrRealtimeEvent::Draft { text } => {
                            if block_asr_interrupt {
                                continue;
                            }
                            last_activity = Instant::now();
                            if !text.is_empty() {
                                let _ = handle.emit_to("main", "voice-event", VoiceEvent::LiveCaption {
                                    text,
                                    is_final: false,
                                });
                            }
                        }
                        fish::AsrRealtimeEvent::Committed { text, user_turn } => {
                            if !user_turn || text.trim().is_empty() || block_asr_interrupt {
                                continue;
                            }
                            last_activity = Instant::now();
                            let _ = handle.emit_to("main", "voice-event", VoiceEvent::LiveCaption {
                                text: text.clone(),
                                is_final: true,
                            });
                            // Cancel any prior speech/turn before launching new spoken turn
                            cancel_tts(
                                &mut active_tts_tx,
                                &mut active_tts_cancel,
                                &mut active_tts_gen,
                                &speaker,
                                &asr_ctrl_tx,
                            );
                            if active_turn_id.take().is_some() {
                                self.assistant.stop();
                            }
                            tts_failed_for_turn = false;
                            lagged_turn = false;
                            assistant_busy.store(true, Ordering::Release);
                            self.update_state(&handle, |snap| {
                                if snap.mode == VoiceMode::Call {
                                    snap.phase = VoicePhase::Thinking;
                                    snap.status = Some(Message::new("voice.state_thinking"));
                                    snap.error = None;
                                }
                            });
                            let ask = Ask {
                                profile_id: profile_id.clone(),
                                question: text,
                                skill: None,
                                references: vec![],
                                voice_mode: true,
                            };
                            match self.assistant.ask(ask).await {
                                Ok(snap) => {
                                    active_turn_id = snap.active_id;
                                    streamed_any_delta = false;
                                    speech_filter = filter::StreamSpeechFilter::new(
                                        self.assistant.config.language(),
                                        self.assistant.config.audio_settings().expressive_cues,
                                    );
                                }
                                Err(err) => {
                                    self.update_state(&handle, |snap| {
                                        set_call_listening(snap);
                                        snap.error = Some(err.0.clone());
                                    });
                                }
                            }
                        }
                        fish::AsrRealtimeEvent::Error { recoverable, .. } if !recoverable => {
                            exit_error = Some(Message::new("error.provider_stream"));
                            break;
                        }
                        fish::AsrRealtimeEvent::SessionDone => {
                            if !cancel.is_cancelled() {
                                exit_error = Some(Message::new("error.stream_interrupted"));
                            }
                            break;
                        }
                        _ => {}
                    }
                }

                ev_res = lifecycle_rx.recv() => {
                    match ev_res {
                        Ok(ev) => match ev {
                            TurnLifecycle::Delta { id, text }
                                if active_turn_id.as_deref() == Some(id.as_str()) =>
                            {
                                last_activity = Instant::now();
                                if lagged_turn || tts_failed_for_turn {
                                    continue;
                                }
                                let pieces = speech_filter.push_delta(&text);
                                for (piece, flush) in pieces {
                                    streamed_any_delta = true;
                                    if active_tts_tx.is_none() {
                                        next_tts_gen = next_tts_gen.wrapping_add(1);
                                        let gen_id = next_tts_gen;
                                        let turn_settings = self.assistant.config.audio_settings();
                                        let (tx, tok) = spawn_live_tts_task(
                                            self.clone(),
                                            handle.clone(),
                                            key.clone(),
                                            turn_settings,
                                            speaker.clone(),
                                            asr_ctrl_tx.clone(),
                                            tts_done_tx.clone(),
                                            gen_id,
                                            cancel.child_token(),
                                        );
                                        active_tts_tx = Some(tx);
                                        active_tts_cancel = Some(tok);
                                        active_tts_gen = Some(gen_id);
                                    }
                                    if let Some(tx) = &active_tts_tx
                                        && tx.send(TtsFeed::Text { text: piece, flush }).is_err()
                                    {
                                        active_tts_tx = None;
                                        break;
                                    }
                                }
                            }
                            TurnLifecycle::ToolStarted { id }
                                if active_turn_id.as_deref() == Some(id.as_str()) =>
                            {
                                self.update_state(&handle, |snap| {
                                    if snap.mode == VoiceMode::Call {
                                        snap.phase = VoicePhase::ToolRunning;
                                        snap.status = Some(Message::new("voice.state_tool"));
                                    }
                                });
                            }
                            TurnLifecycle::AnswerReset { id }
                                if active_turn_id.as_deref() == Some(id.as_str()) =>
                            {
                                // ISS-14: Discard preamble speech cleanly before post-tool answer streams
                                cancel_tts(
                                    &mut active_tts_tx,
                                    &mut active_tts_cancel,
                                    &mut active_tts_gen,
                                    &speaker,
                                    &asr_ctrl_tx,
                                );
                                streamed_any_delta = false;
                                tts_failed_for_turn = false;
                                lagged_turn = false;
                                speech_filter = filter::StreamSpeechFilter::new(
                                    self.assistant.config.language(),
                                    self.assistant.config.audio_settings().expressive_cues,
                                );
                                self.update_state(&handle, |snap| {
                                    if snap.mode == VoiceMode::Call {
                                        snap.phase = VoicePhase::Thinking;
                                        snap.status = Some(Message::new("voice.state_thinking"));
                                    }
                                });
                            }
                            TurnLifecycle::Complete { id, answer }
                                if active_turn_id.as_deref() == Some(id.as_str()) =>
                            {
                                last_activity = Instant::now();
                                active_turn_id = None;
                                finish_turn_speech(
                                    &self,
                                    &handle,
                                    &key,
                                    &speaker,
                                    &asr_ctrl_tx,
                                    &tts_done_tx,
                                    &cancel,
                                    &mut active_tts_tx,
                                    &mut active_tts_cancel,
                                    &mut active_tts_gen,
                                    &mut next_tts_gen,
                                    tts_failed_for_turn,
                                    streamed_any_delta,
                                    lagged_turn,
                                    &mut speech_filter,
                                    &answer,
                                );
                            }
                            TurnLifecycle::Stopped { id }
                                if active_turn_id.as_deref() == Some(id.as_str()) =>
                            {
                                active_turn_id = None;
                                tts_failed_for_turn = false;
                                lagged_turn = false;
                                cancel_tts(
                                    &mut active_tts_tx,
                                    &mut active_tts_cancel,
                                    &mut active_tts_gen,
                                    &speaker,
                                    &asr_ctrl_tx,
                                );
                                self.update_state(&handle, set_call_listening);
                            }
                            TurnLifecycle::Failed { id, status }
                                if active_turn_id.as_deref() == Some(id.as_str()) =>
                            {
                                active_turn_id = None;
                                tts_failed_for_turn = false;
                                lagged_turn = false;
                                cancel_tts(
                                    &mut active_tts_tx,
                                    &mut active_tts_cancel,
                                    &mut active_tts_gen,
                                    &speaker,
                                    &asr_ctrl_tx,
                                );
                                self.update_state(&handle, |snap| {
                                    set_call_listening(snap);
                                    snap.error = Some(status.clone());
                                });
                            }
                            _ => {}
                        },
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            // Reconcile active turn directly against Assistant snapshot so missed
                            // Complete / Failed / Stopped / AnswerReset events never wedge the call.
                            if let Some(turn_id) = active_turn_id.clone() {
                                let snap = self.assistant.snapshot();
                                let turn = snap.turns.iter().find(|t| t.id == turn_id);
                                match turn.map(|t| t.state) {
                                    Some("complete") => {
                                        last_activity = Instant::now();
                                        active_turn_id = None;
                                        cancel_tts(
                                            &mut active_tts_tx,
                                            &mut active_tts_cancel,
                                            &mut active_tts_gen,
                                            &speaker,
                                            &asr_ctrl_tx,
                                        );
                                        let answer =
                                            turn.map(|t| t.answer.clone()).unwrap_or_default();
                                        finish_turn_speech(
                                            &self,
                                            &handle,
                                            &key,
                                            &speaker,
                                            &asr_ctrl_tx,
                                            &tts_done_tx,
                                            &cancel,
                                            &mut active_tts_tx,
                                            &mut active_tts_cancel,
                                            &mut active_tts_gen,
                                            &mut next_tts_gen,
                                            tts_failed_for_turn,
                                            false,
                                            true,
                                            &mut speech_filter,
                                            &answer,
                                        );
                                    }
                                    Some("stopped") => {
                                        active_turn_id = None;
                                        tts_failed_for_turn = false;
                                        lagged_turn = false;
                                        cancel_tts(
                                            &mut active_tts_tx,
                                            &mut active_tts_cancel,
                                            &mut active_tts_gen,
                                            &speaker,
                                            &asr_ctrl_tx,
                                        );
                                        self.update_state(&handle, set_call_listening);
                                    }
                                    Some("failed") => {
                                        let err_msg = turn
                                            .and_then(|t| t.status.clone())
                                            .unwrap_or_else(|| {
                                                Message::new("error.provider_stream")
                                            });
                                        active_turn_id = None;
                                        tts_failed_for_turn = false;
                                        lagged_turn = false;
                                        cancel_tts(
                                            &mut active_tts_tx,
                                            &mut active_tts_cancel,
                                            &mut active_tts_gen,
                                            &speaker,
                                            &asr_ctrl_tx,
                                        );
                                        self.update_state(&handle, |snap| {
                                            set_call_listening(snap);
                                            snap.error = Some(err_msg);
                                        });
                                    }
                                    Some("running") => {
                                        cancel_tts(
                                            &mut active_tts_tx,
                                            &mut active_tts_cancel,
                                            &mut active_tts_gen,
                                            &speaker,
                                            &asr_ctrl_tx,
                                        );
                                        streamed_any_delta = false;
                                        lagged_turn = true;
                                        speech_filter = filter::StreamSpeechFilter::new(
                                            self.assistant.config.language(),
                                            self.assistant.config.audio_settings().expressive_cues,
                                        );
                                    }
                                    _ => {
                                        active_turn_id = None;
                                        tts_failed_for_turn = false;
                                        lagged_turn = false;
                                        cancel_tts(
                                            &mut active_tts_tx,
                                            &mut active_tts_cancel,
                                            &mut active_tts_gen,
                                            &speaker,
                                            &asr_ctrl_tx,
                                        );
                                        self.update_state(&handle, set_call_listening);
                                    }
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }

        // Clean unconditional teardown
        assistant_busy.store(false, Ordering::Release);
        cancel.cancel();
        cancel_tts(
            &mut active_tts_tx,
            &mut active_tts_cancel,
            &mut active_tts_gen,
            &speaker,
            &asr_ctrl_tx,
        );
        drop(asr_event_rx);
        drop(asr_ctrl_tx);
        let _ = asr_transport.await;
        speaker.shutdown();

        let latest_settings = self.assistant.config.audio_settings();
        let was_active = {
            let mut st = self.state.lock().unwrap();
            let same = st.call.as_ref().is_some_and(|c| Arc::ptr_eq(&c.speaker, &speaker));
            if same {
                st.call = None;
                st.snapshot = VoiceSnapshot {
                    mode: VoiceMode::Idle,
                    phase: if exit_error.is_some() {
                        VoicePhase::Error
                    } else {
                        VoicePhase::Idle
                    },
                    model: latest_settings.tts_model,
                    input_mode: latest_settings.voice_input_mode,
                    dictation_mode: latest_settings.dictation_mode,
                    turn_id: None,
                    mic_active: false,
                    muted: false,
                    ptt_active: false,
                    status: None,
                    error: exit_error,
                };
            }
            same
        };
        if was_active {
            self.emit_state(&handle);
            crate::tray::sync_tray_menu(&handle);
        }
    }
}
