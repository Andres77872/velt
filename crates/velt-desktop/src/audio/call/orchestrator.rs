use super::{
    asr::{AsrBridgeEvent, AsrCtrl, AsrInputMsg, run_asr_transport},
    tts::{TtsFeed, TtsTaskEvent, spawn_live_tts_task},
};
use crate::VoiceHost;
use crate::audio::{
    AudioService,
    speaker::SpeakerHandle,
    state::{CallInterrupt, set_call_listening},
};
use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, mpsc, watch};
use tokio_util::sync::CancellationToken;
use velt_core::{
    Result,
    audio::{
        VOICE_IDLE_TIMEOUT, VOICE_MAX_SESSION, VoiceEvent, VoiceInputMode, VoiceMode, VoicePhase,
        VoiceSnapshot, filter, fish,
    },
    locale::{Language, Message},
    session::{Ask, TurnLifecycle, VoicePreflight},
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

struct TurnStateSummary {
    state: &'static str,
    answer: String,
    end_call: bool,
    status: Option<Message>,
}

// Bound paid speculative requests. Allow one correction after Fish explicitly
// revokes its first prediction. Further pauses wait for the final transcript.
const MAX_EARLY_ATTEMPTS: u8 = 2;

#[derive(Default)]
pub(super) struct EarlyAttempts {
    count: u8,
    awaiting_resume: bool,
}

impl EarlyAttempts {
    pub(super) fn available(&self) -> bool {
        !self.awaiting_resume && self.count < MAX_EARLY_ATTEMPTS
    }

    pub(super) fn started(&mut self) {
        self.count += 1;
        self.awaiting_resume = true;
    }

    pub(super) fn resumed(&mut self) {
        self.awaiting_resume = false;
    }
}

/// Private to one ASR turn. Neither future can publish a caption, play
/// audio or run tools. Only an identical, confirmed user turn can claim them.
struct EarlyTurn {
    text: String,
    model: Option<VoicePreflight>,
    speech: Option<fish::TtsPreconnect>,
    mode: watch::Receiver<(u64, VoiceInputMode)>,
    expires: tokio::time::Instant,
}

impl EarlyTurn {
    fn matches(&self, text: &str) -> bool {
        self.text == text
            && matches!(self.mode.has_changed(), Ok(false))
            && tokio::time::Instant::now() < self.expires
    }

    async fn invalidated(&mut self) {
        let _ = tokio::time::timeout_at(self.expires, self.mode.changed()).await;
    }
}

/// Explicit device controls also work on profiles without function calling.
/// Only accept a whole command, never a matching fragment in a conversation.
pub(super) fn is_hangup_command(text: &str) -> bool {
    let command = text
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '!' | '¡'))
        .to_lowercase();
    matches!(
        command.as_str(),
        "cuelga"
            | "cuelga la llamada"
            | "termina la llamada"
            | "finaliza la llamada"
            | "hang up"
            | "end the call"
            | "end call"
    )
}

trait CallHost: Send + Sync {
    fn stop_capture(&self);
    fn language(&self) -> Language;
    fn expressive_cues(&self) -> bool;
    fn is_speaker_playing(&self) -> bool;
    fn interrupt_speaker(&self);
    fn speaker_epoch(&self) -> u64;
    fn pause_speaker(&self, paused: bool);
    fn stop_assistant(&self);
    fn anticipate(&self, profile_id: &str, text: String) -> Option<EarlyTurn>;
    fn preconnect(&self) -> Option<fish::TtsPreconnect>;
    fn ask(
        &self,
        ask: Ask,
        preflight: Option<VoicePreflight>,
    ) -> impl Future<Output = Result<Option<String>>> + Send;
    fn lookup_turn(&self, turn_id: &str) -> Option<TurnStateSummary>;
    fn emit_caption(&self, text: String, is_final: bool);
    fn update_state(&self, change: impl FnOnce(&mut VoiceSnapshot));
    fn spawn_tts(
        &self,
        preconnect: Option<fish::TtsPreconnect>,
        asr_ctrl_tx: mpsc::Sender<AsrCtrl>,
        tts_done_tx: mpsc::UnboundedSender<TtsTaskEvent>,
        gen_id: u64,
        cancel: CancellationToken,
    ) -> (mpsc::UnboundedSender<TtsFeed>, CancellationToken);
}

struct LiveCallHost {
    capture_cancel: CancellationToken,
    service: Arc<AudioService>,
    handle: VoiceHost,
    key: String,
    speaker: Arc<SpeakerHandle>,
}

impl CallHost for LiveCallHost {
    fn stop_capture(&self) {
        self.capture_cancel.cancel();
        {
            let mut state = self.service.state.lock().unwrap();
            if !state
                .call
                .as_ref()
                .is_some_and(|call| Arc::ptr_eq(&call.speaker, &self.speaker))
            {
                return;
            }
            state.snapshot.mic_active = false;
            state.snapshot.ptt_active = false;
            state.snapshot.status = Some(Message::new("voice.state_ending"));
        }
        self.service.emit_state(&self.handle);
        self.handle.sync_tray();
    }

    fn language(&self) -> Language {
        self.service.assistant.config.language()
    }

    fn expressive_cues(&self) -> bool {
        self.service
            .assistant
            .config
            .audio_settings()
            .expressive_cues
    }

    fn is_speaker_playing(&self) -> bool {
        self.speaker.is_playing()
    }

    fn speaker_epoch(&self) -> u64 {
        self.speaker.current_epoch()
    }

    fn pause_speaker(&self, paused: bool) {
        self.speaker.set_paused(paused);
    }
    fn interrupt_speaker(&self) {
        self.speaker.interrupt();
    }

    fn stop_assistant(&self) {
        self.service.assistant.stop();
    }

    fn anticipate(&self, profile_id: &str, text: String) -> Option<EarlyTurn> {
        let mode = {
            let state = self.service.state.lock().unwrap();
            let call = state.call.as_ref()?;
            if !Arc::ptr_eq(&call.speaker, &self.speaker) || call.muted.load(Ordering::Acquire) {
                return None;
            }
            call.mode_tx.subscribe()
        };
        if mode.borrow().1 != VoiceInputMode::HandsFree {
            return None;
        }
        Some(EarlyTurn {
            model: self.service.assistant.preflight_voice(profile_id, &text),
            speech: self.preconnect(),
            text,
            mode,
            // Don't retain an unread response through a stalled ASR session.
            expires: tokio::time::Instant::now()
                + Duration::from_millis(u64::from(fish::FISH_ASR_AUTO_SILENCE_TIMEOUT_MS)),
        })
    }

    fn preconnect(&self) -> Option<fish::TtsPreconnect> {
        let model = self.service.assistant.config.audio_settings().tts_model;
        Some(fish::TtsPreconnect::new(&self.key, model))
    }

    async fn ask(&self, ask: Ask, preflight: Option<VoicePreflight>) -> Result<Option<String>> {
        self.service
            .assistant
            .ask_with_preflight(ask, preflight)
            .await
            .map(|snap| snap.active_id)
    }

    fn lookup_turn(&self, turn_id: &str) -> Option<TurnStateSummary> {
        let snap = self.service.assistant.snapshot();
        snap.turns
            .into_iter()
            .find(|t| t.id == turn_id)
            .map(|t| TurnStateSummary {
                state: t.state,
                answer: t.answer,
                end_call: t.end_call,
                status: t.status,
            })
    }

    fn emit_caption(&self, text: String, is_final: bool) {
        self.handle.emit(VoiceEvent::LiveCaption { text, is_final });
    }

    fn update_state(&self, change: impl FnOnce(&mut VoiceSnapshot)) {
        self.service.update_state(&self.handle, change);
    }

    fn spawn_tts(
        &self,
        preconnect: Option<fish::TtsPreconnect>,
        asr_ctrl_tx: mpsc::Sender<AsrCtrl>,
        tts_done_tx: mpsc::UnboundedSender<TtsTaskEvent>,
        gen_id: u64,
        cancel: CancellationToken,
    ) -> (mpsc::UnboundedSender<TtsFeed>, CancellationToken) {
        let turn_settings = self.service.assistant.config.audio_settings();
        spawn_live_tts_task(
            self.service.clone(),
            self.handle.clone(),
            self.key.clone(),
            turn_settings,
            preconnect,
            self.speaker.clone(),
            asr_ctrl_tx,
            tts_done_tx,
            gen_id,
            cancel,
        )
    }
}

#[derive(Clone, Copy)]
struct CallTimeouts {
    idle: Duration,
    max_session: Duration,
    tick: Duration,
}

impl Default for CallTimeouts {
    fn default() -> Self {
        Self {
            idle: VOICE_IDLE_TIMEOUT,
            max_session: VOICE_MAX_SESSION,
            tick: Duration::from_secs(5),
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_call_orchestrator_loop<H: CallHost>(
    host: &H,
    profile_id: String,
    barge_in: bool,
    asr_ctrl_tx: &mpsc::Sender<AsrCtrl>,
    asr_event_rx: &mut mpsc::Receiver<AsrBridgeEvent>,
    tts_done_tx: &mpsc::UnboundedSender<TtsTaskEvent>,
    tts_done_rx: &mut mpsc::UnboundedReceiver<TtsTaskEvent>,
    lifecycle_rx: &mut broadcast::Receiver<TurnLifecycle>,
    interrupt_rx: &mut mpsc::Receiver<CallInterrupt>,
    assistant_busy: &Arc<AtomicBool>,
    asr_turn_open: &Arc<AtomicBool>,
    cancel: &CancellationToken,
    timeouts: CallTimeouts,
) -> Option<Message> {
    let mut active_turn_id: Option<String> = None;
    let mut early: Option<EarlyTurn> = None;
    let mut attempts = EarlyAttempts::default();
    let mut preconnect = None;
    let mut ending = false;
    let mut active_tts_tx: Option<mpsc::UnboundedSender<TtsFeed>> = None;
    let mut active_tts_cancel: Option<CancellationToken> = None;
    let mut active_tts_gen: Option<u64> = None;
    let mut next_tts_gen = 0u64;
    let mut tts_failed_for_turn = false;
    let mut lagged_turn = false;
    // A local onset pauses only playout. Keep the TTS generation alive
    // until Fish commits a meaningful turn, or resume on a false alarm.
    let mut paused_at: Option<tokio::time::Instant> = None;
    const PAUSE_IDLE_LIMIT: Duration = Duration::from_secs(6);
    let resume_speech = || {
        host.pause_speaker(false);
        let _ = asr_ctrl_tx.try_send(AsrCtrl::AgentSpeaking(host.is_speaker_playing()));
    };
    let mut streamed_any_delta = false;
    let mut speech_filter =
        filter::StreamSpeechFilter::new(host.language(), host.expressive_cues());

    let session_start = Instant::now();
    let mut last_activity = Instant::now();
    let mut speech_started_at: Option<Instant> = None;
    let mut ignore_asr_until: Option<Instant> = None;
    let mut idle_tick = tokio::time::interval(timeouts.tick);
    let mut exit_error: Option<Message> = None;

    let cancel_tts = |tts_tx: &mut Option<mpsc::UnboundedSender<TtsFeed>>,
                      tts_cancel: &mut Option<CancellationToken>,
                      tts_gen: &mut Option<u64>,
                      asr_ctrl: &mpsc::Sender<AsrCtrl>| {
        *tts_gen = None;
        if let Some(tok) = tts_cancel.take() {
            tok.cancel();
        }
        tts_tx.take();
        host.interrupt_speaker();
        let _ = asr_ctrl.try_send(AsrCtrl::AgentSpeaking(false));
    };

    let finish_turn_speech = |asr_ctrl_tx: &mpsc::Sender<AsrCtrl>,
                              tts_done_tx: &mpsc::UnboundedSender<TtsTaskEvent>,
                              cancel: &CancellationToken,
                              preconnect: Option<fish::TtsPreconnect>,
                              active_tts_tx: &mut Option<mpsc::UnboundedSender<TtsFeed>>,
                              active_tts_cancel: &mut Option<CancellationToken>,
                              active_tts_gen: &mut Option<u64>,
                              next_tts_gen: &mut u64,
                              tts_failed_for_turn: &mut bool,
                              streamed_any_delta: bool,
                              lagged_turn: bool,
                              speech_filter: &mut filter::StreamSpeechFilter,
                              answer: &str| {
        let tail = if streamed_any_delta && !lagged_turn {
            speech_filter.finish()
        } else {
            // ISS-15 (non-streaming / OpenRouter retry) or lagged turn fallback
            let prepared =
                filter::prepare_read_aloud(answer, host.language(), host.expressive_cues());
            if prepared.is_empty() {
                vec![]
            } else {
                vec![(prepared, true)]
            }
        };

        if *tts_failed_for_turn {
            active_tts_tx.take();
            if active_tts_gen.is_none() {
                host.update_state(set_call_listening);
            }
            return;
        }

        if !tail.is_empty() && active_tts_tx.is_none() && active_tts_gen.is_none() {
            *next_tts_gen = next_tts_gen.wrapping_add(1);
            let gen_id = *next_tts_gen;
            let (tx, tok) = host.spawn_tts(
                preconnect,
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
                // Keep `active_tts_gen` intact so the dying TTS task's impending `Finished`
                // event surfaces its error and transitions the call back to listening cleanly.
                *tts_failed_for_turn = true;
            }
        } else if active_tts_gen.is_none() {
            host.update_state(set_call_listening);
        }
    };

    loop {
        if ending && active_tts_gen.is_none() {
            break;
        }
        if active_turn_id.is_none() {
            preconnect = None;
        }
        if active_tts_gen.is_none() {
            paused_at = None;
        }
        assistant_busy.store(
            active_turn_id.is_some() || active_tts_gen.is_some(),
            Ordering::Release,
        );
        tokio::select! {
            _ = cancel.cancelled() => break,

            _ = async { early.as_mut().unwrap().invalidated().await }, if early.is_some() => {
                early = None;
            }

            _ = async {
                tokio::time::sleep_until(paused_at.unwrap() + PAUSE_IDLE_LIMIT).await
            }, if paused_at.is_some() => {
                paused_at = None;
                resume_speech();
            }

            _ = idle_tick.tick() => {
                if session_start.elapsed() >= timeouts.max_session {
                    exit_error = Some(Message::new("error.audio_session_limit"));
                    break;
                }
                if active_turn_id.is_none()
                    && active_tts_gen.is_none()
                    && !host.is_speaker_playing()
                    && last_activity.elapsed() >= timeouts.idle
                {
                    exit_error = Some(Message::new("error.audio_idle_timeout"));
                    break;
                }
            }

            Some(interrupt) = interrupt_rx.recv() => {
                match interrupt {
                    CallInterrupt::Pause(epoch) => {
                        if !ending && barge_in && paused_at.is_none()
                            && active_tts_gen.is_some() && host.is_speaker_playing()
                            && epoch == host.speaker_epoch()
                        {
                            host.pause_speaker(true);
                            paused_at = Some(tokio::time::Instant::now());
                            let _ = asr_ctrl_tx.try_send(AsrCtrl::AgentSpeaking(false));
                        }
                        continue;
                    }
                    CallInterrupt::Resume => {
                        if paused_at.take().is_some() {
                            resume_speech();
                        }
                        continue;
                    }
                    CallInterrupt::Stop => paused_at = None,
                }
                early = None;
                if ending {
                    break;
                }
                last_activity = Instant::now();
                ignore_asr_until = None;
                cancel_tts(
                    &mut active_tts_tx,
                    &mut active_tts_cancel,
                    &mut active_tts_gen,
                    asr_ctrl_tx,
                );
                if active_turn_id.take().is_some() {
                    host.stop_assistant();
                }
                tts_failed_for_turn = false;
                lagged_turn = false;
                host.update_state(|snap| {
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
                if paused_at.take().is_some() {
                    host.pause_speaker(false);
                }
                active_tts_gen = None;
                active_tts_tx = None;
                active_tts_cancel = None;
                if speaker_failed {
                    exit_error = Some(Message::new("error.audio_device"));
                    break;
                }
                // Finished arrives after playback drains. Only this generation
                // can finish the farewell. An interrupt above can skip it.
                if ending {
                    exit_error = error;
                    break;
                }
                if !barge_in && active_turn_id.is_none() {
                    ignore_asr_until = Some(Instant::now() + Duration::from_millis(300));
                }
                if let Some(err) = error {
                    tts_failed_for_turn = true;
                    let turn_done = active_turn_id.is_none();
                    host.update_state(|snap| {
                        if snap.mode == VoiceMode::Call {
                            snap.error = Some(err);
                            if turn_done || snap.phase == VoicePhase::Speaking {
                                set_call_listening(snap);
                            }
                        }
                    });
                } else if active_turn_id.is_none() {
                    host.update_state(set_call_listening);
                }
            }

            bridge_ev = asr_event_rx.recv(), if !ending => {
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
                        if let Some(last_activity) = &mut paused_at {
                            *last_activity = tokio::time::Instant::now();
                        }
                    }
                    fish::AsrRealtimeEvent::Committed { .. } => {
                        asr_turn_open.store(false, Ordering::Release);
                    }
                    _ => {}
                }
                let block_asr_interrupt = should_block_asr_interrupt(
                    barge_in,
                    host.is_speaker_playing(),
                    active_turn_id.is_some(),
                    active_tts_gen.is_some(),
                    ignore_asr_until,
                    Instant::now(),
                );
                match ev {
                    fish::AsrRealtimeEvent::SpeechStart if !block_asr_interrupt => {
                        early = None;
                        attempts = EarlyAttempts::default();
                        speech_started_at.get_or_insert_with(Instant::now);
                    }
                    fish::AsrRealtimeEvent::TurnResumed => {
                        early = None;
                        attempts.resumed();
                    }
                    fish::AsrRealtimeEvent::EagerEndOfTurn { text }
                        if attempts.available() && !block_asr_interrupt && active_turn_id.is_none()
                            && (active_tts_gen.is_none() || paused_at.is_some()) && filter::has_call_content(&text)
                            && !is_hangup_command(&text) && !cancel.is_cancelled() =>
                    {
                        attempts.started();
                        early = host.anticipate(&profile_id, text);
                    }
                    fish::AsrRealtimeEvent::UserTurnTaken => {
                        early = None;
                        if !block_asr_interrupt {
                            speech_started_at.get_or_insert_with(Instant::now);
                        }
                        if barge_in && paused_at.is_none()
                            && (host.is_speaker_playing()
                                || active_turn_id.is_some()
                                || active_tts_gen.is_some())
                        {
                            cancel_tts(
                                &mut active_tts_tx,
                                &mut active_tts_cancel,
                                &mut active_tts_gen,
                                asr_ctrl_tx,
                            );
                            if active_turn_id.take().is_some() {
                                host.stop_assistant();
                            }
                            tts_failed_for_turn = false;
                            lagged_turn = false;
                            host.update_state(|snap| {
                                set_call_listening(snap);
                                snap.error = None;
                            });
                        }
                    }
                    fish::AsrRealtimeEvent::Draft { text } => {
                        if block_asr_interrupt {
                            continue;
                        }
                        speech_started_at.get_or_insert_with(Instant::now);
                        if filter::has_call_content(&text) {
                            last_activity = Instant::now();
                            host.emit_caption(text, false);
                        }
                    }
                    fish::AsrRealtimeEvent::Committed { text, user_turn } => {
                        attempts = EarlyAttempts::default();
                        let candidate = early.take().filter(|pending| pending.matches(&text));
                        let spoken_ms = speech_started_at
                            .take()
                            .map(|start| start.elapsed().as_millis() as u64)
                            .filter(|&ms| ms > 0);
                        let was_paused = paused_at.take().is_some();
                        if !user_turn || block_asr_interrupt || !filter::has_call_content(&text) {
                            if was_paused {
                                resume_speech();
                            }
                            host.emit_caption(String::new(), true);
                            continue;
                        }
                        last_activity = Instant::now();
                        host.emit_caption(text.clone(), true);
                        // Cancel any prior speech/turn before launching new spoken turn
                        cancel_tts(
                            &mut active_tts_tx,
                            &mut active_tts_cancel,
                            &mut active_tts_gen,
                            asr_ctrl_tx,
                        );
                        if active_turn_id.take().is_some() {
                            host.stop_assistant();
                        }
                        if is_hangup_command(&text) {
                            break;
                        }
                        let model = if let Some(pending) = candidate {
                            preconnect = pending.speech;
                            pending.model
                        } else {
                            // Manual PTT and automatic turns without an eager hint
                            // still overlap the WebSocket upgrade with inference.
                            preconnect = host.preconnect();
                            None
                        };
                        tts_failed_for_turn = false;
                        lagged_turn = false;
                        assistant_busy.store(true, Ordering::Release);
                        host.update_state(|snap| {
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
                            spoken_ms,
                        };
                        match host.ask(ask, model).await {
                            Ok(turn_id) => {
                                active_turn_id = turn_id;
                                streamed_any_delta = false;
                                speech_filter = filter::StreamSpeechFilter::new(
                                    host.language(),
                                    host.expressive_cues(),
                                );
                            }
                            Err(err) => {
                                host.update_state(|snap| {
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

            ev_res = lifecycle_rx.recv(), if !ending => {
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
                                if active_tts_tx.is_none() && active_tts_gen.is_none() {
                                    next_tts_gen = next_tts_gen.wrapping_add(1);
                                    let gen_id = next_tts_gen;
                                    let (tx, tok) = host.spawn_tts(
                                        preconnect.take(),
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
                                    // Do not spawn a duplicate TTS session before the dying one's
                                    // `TtsTaskEvent::Finished` arrives and surfaces its error.
                                    active_tts_tx = None;
                                    tts_failed_for_turn = true;
                                    break;
                                }
                            }
                        }
                        TurnLifecycle::ToolStarted { id }
                            if active_turn_id.as_deref() == Some(id.as_str()) =>
                        {
                            host.update_state(|snap| {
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
                                asr_ctrl_tx,
                            );
                            streamed_any_delta = false;
                            if preconnect.is_none() {
                                preconnect = host.preconnect();
                            }
                            tts_failed_for_turn = false;
                            lagged_turn = false;
                            speech_filter = filter::StreamSpeechFilter::new(
                                host.language(),
                                host.expressive_cues(),
                            );
                            host.update_state(|snap| {
                                if snap.mode == VoiceMode::Call {
                                    snap.phase = VoicePhase::Thinking;
                                    snap.status = Some(Message::new("voice.state_thinking"));
                                }
                            });
                        }
                        TurnLifecycle::Complete { id, answer, end_call }
                            if active_turn_id.as_deref() == Some(id.as_str()) =>
                        {
                            last_activity = Instant::now();
                            active_turn_id = None;
                            ending = end_call;
                            if ending {
                                host.stop_capture();
                            }
                            finish_turn_speech(
                                asr_ctrl_tx,
                                tts_done_tx,
                                cancel,
                                preconnect.take(),
                                &mut active_tts_tx,
                                &mut active_tts_cancel,
                                &mut active_tts_gen,
                                &mut next_tts_gen,
                                &mut tts_failed_for_turn,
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
                                asr_ctrl_tx,
                            );
                            host.update_state(set_call_listening);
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
                                asr_ctrl_tx,
                            );
                            host.update_state(|snap| {
                                set_call_listening(snap);
                                snap.error = Some(status.clone());
                            });
                        }
                        _ => {}
                    },
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // Reconcile active turn directly against Assistant snapshot so missed
                        // Complete / Failed / Stopped / AnswerReset events never wedge the call.
                        if let Some(turn_id) = active_turn_id.clone() {
                            let turn = host.lookup_turn(&turn_id);
                            match turn.as_ref().map(|t| t.state) {
                                Some("complete") => {
                                    last_activity = Instant::now();
                                    active_turn_id = None;
                                    cancel_tts(
                                        &mut active_tts_tx,
                                        &mut active_tts_cancel,
                                        &mut active_tts_gen,
                                        asr_ctrl_tx,
                                    );
                                    ending = turn.as_ref().is_some_and(|t| t.end_call);
                                    if ending {
                                        host.stop_capture();
                                    }
                                    let answer = turn.map(|t| t.answer).unwrap_or_default();
                                    finish_turn_speech(
                                        asr_ctrl_tx,
                                        tts_done_tx,
                                        cancel,
                                        preconnect.take(),
                                        &mut active_tts_tx,
                                        &mut active_tts_cancel,
                                        &mut active_tts_gen,
                                        &mut next_tts_gen,
                                        &mut tts_failed_for_turn,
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
                                        asr_ctrl_tx,
                                    );
                                    host.update_state(set_call_listening);
                                }
                                Some("failed") => {
                                    let err_msg = turn
                                        .and_then(|t| t.status)
                                        .unwrap_or_else(|| Message::new("error.provider_stream"));
                                    active_turn_id = None;
                                    tts_failed_for_turn = false;
                                    lagged_turn = false;
                                    cancel_tts(
                                        &mut active_tts_tx,
                                        &mut active_tts_cancel,
                                        &mut active_tts_gen,
                                        asr_ctrl_tx,
                                    );
                                    host.update_state(|snap| {
                                        set_call_listening(snap);
                                        snap.error = Some(err_msg);
                                    });
                                }
                                Some("running") => {
                                    cancel_tts(
                                        &mut active_tts_tx,
                                        &mut active_tts_cancel,
                                        &mut active_tts_gen,
                                        asr_ctrl_tx,
                                    );
                                    streamed_any_delta = false;
                                    lagged_turn = true;
                                    speech_filter = filter::StreamSpeechFilter::new(
                                        host.language(),
                                        host.expressive_cues(),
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
                                        asr_ctrl_tx,
                                    );
                                    host.update_state(set_call_listening);
                                }
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }

    assistant_busy.store(false, Ordering::Release);
    cancel_tts(
        &mut active_tts_tx,
        &mut active_tts_cancel,
        &mut active_tts_gen,
        asr_ctrl_tx,
    );
    exit_error
}

impl AudioService {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_call_orchestrator(
        self: Arc<Self>,
        handle: VoiceHost,
        profile_id: String,
        key: String,
        barge_in: bool,
        initial_mode: VoiceInputMode,
        asr_ws: fish::FishWsStream,
        asr_input_rx: mpsc::Receiver<AsrInputMsg>,
        mode_rx: watch::Receiver<(u64, VoiceInputMode)>,
        mut interrupt_rx: mpsc::Receiver<CallInterrupt>,
        speaker: Arc<SpeakerHandle>,
        assistant_busy: Arc<AtomicBool>,
        asr_turn_open: Arc<AtomicBool>,
        capture_cancel: CancellationToken,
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
        let host = LiveCallHost {
            capture_cancel,
            service: self.clone(),
            handle: handle.clone(),
            key,
            speaker: speaker.clone(),
        };

        let exit_error = run_call_orchestrator_loop(
            &host,
            profile_id,
            barge_in,
            &asr_ctrl_tx,
            &mut asr_event_rx,
            &tts_done_tx,
            &mut tts_done_rx,
            &mut lifecycle_rx,
            &mut interrupt_rx,
            &assistant_busy,
            &asr_turn_open,
            &cancel,
            CallTimeouts::default(),
        )
        .await;

        // Clean unconditional teardown
        cancel.cancel();
        drop(asr_event_rx);
        drop(asr_ctrl_tx);
        let _ = asr_transport.await;
        self.finish_call(&handle, &speaker, exit_error);
    }

    pub(super) fn finish_call(
        &self,
        handle: &VoiceHost,
        speaker: &Arc<SpeakerHandle>,
        exit_error: Option<Message>,
    ) {
        speaker.shutdown();

        let latest_settings = self.assistant.config.audio_settings();
        let was_active = {
            let mut st = self.state.lock().unwrap();
            let same = st
                .call
                .as_ref()
                .is_some_and(|c| Arc::ptr_eq(&c.speaker, speaker));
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
                    call_engine: latest_settings.call_engine,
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
            self.emit_state(handle);
            handle.sync_tray();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct SpawnedTts {
        gen_id: u64,
        rx: mpsc::UnboundedReceiver<TtsFeed>,
        cancel: CancellationToken,
    }

    struct MockCallHost {
        snapshot: Mutex<VoiceSnapshot>,
        captions: Mutex<Vec<(String, bool)>>,
        asks: Mutex<Vec<Ask>>,
        predictions: Mutex<Vec<String>>,
        stops: Mutex<usize>,
        speaker_interrupts: Mutex<usize>,
        speaker_playing: AtomicBool,
        next_turn_seq: Mutex<u64>,
        spawned_tts: Mutex<Vec<SpawnedTts>>,
        drop_next_tts_rx: AtomicBool,
        lookup: Mutex<Option<TurnStateSummary>>,
    }

    impl MockCallHost {
        fn new() -> Self {
            Self {
                snapshot: Mutex::new(VoiceSnapshot {
                    mode: VoiceMode::Call,
                    phase: VoicePhase::Listening,
                    mic_active: true,
                    ..VoiceSnapshot::default()
                }),
                captions: Mutex::new(Vec::new()),
                asks: Mutex::new(Vec::new()),
                predictions: Mutex::new(Vec::new()),
                stops: Mutex::new(0),
                speaker_interrupts: Mutex::new(0),
                speaker_playing: AtomicBool::new(false),
                next_turn_seq: Mutex::new(0),
                spawned_tts: Mutex::new(Vec::new()),
                drop_next_tts_rx: AtomicBool::new(false),
                lookup: Mutex::new(None),
            }
        }
    }

    impl CallHost for MockCallHost {
        fn stop_capture(&self) {
            self.update_state(|snap| snap.mic_active = false);
        }

        fn language(&self) -> Language {
            Language::English
        }

        fn expressive_cues(&self) -> bool {
            false
        }

        fn is_speaker_playing(&self) -> bool {
            self.speaker_playing.load(Ordering::Acquire)
        }

        fn speaker_epoch(&self) -> u64 {
            *self.speaker_interrupts.lock().unwrap() as u64
        }

        fn pause_speaker(&self, _: bool) {}

        fn interrupt_speaker(&self) {
            *self.speaker_interrupts.lock().unwrap() += 1;
            self.speaker_playing.store(false, Ordering::Release);
        }

        fn stop_assistant(&self) {
            *self.stops.lock().unwrap() += 1;
        }

        fn anticipate(&self, _: &str, text: String) -> Option<EarlyTurn> {
            self.predictions.lock().unwrap().push(text);
            None
        }

        fn preconnect(&self) -> Option<fish::TtsPreconnect> {
            None
        }

        async fn ask(&self, ask: Ask, _: Option<VoicePreflight>) -> Result<Option<String>> {
            self.asks.lock().unwrap().push(ask);
            let mut seq = self.next_turn_seq.lock().unwrap();
            *seq += 1;
            Ok(Some(format!("turn-{seq}")))
        }

        fn lookup_turn(&self, _turn_id: &str) -> Option<TurnStateSummary> {
            self.lookup.lock().unwrap().take()
        }

        fn emit_caption(&self, text: String, is_final: bool) {
            self.captions.lock().unwrap().push((text, is_final));
        }

        fn update_state(&self, change: impl FnOnce(&mut VoiceSnapshot)) {
            let mut snap = self.snapshot.lock().unwrap();
            change(&mut snap);
        }

        fn spawn_tts(
            &self,
            _: Option<fish::TtsPreconnect>,
            _asr_ctrl_tx: mpsc::Sender<AsrCtrl>,
            _tts_done_tx: mpsc::UnboundedSender<TtsTaskEvent>,
            gen_id: u64,
            cancel: CancellationToken,
        ) -> (mpsc::UnboundedSender<TtsFeed>, CancellationToken) {
            let (tx, rx) = mpsc::unbounded_channel();
            if self.drop_next_tts_rx.swap(false, Ordering::AcqRel) {
                drop(rx);
            } else {
                self.spawned_tts.lock().unwrap().push(SpawnedTts {
                    gen_id,
                    rx,
                    cancel: cancel.clone(),
                });
            }
            (tx, cancel)
        }
    }

    #[test]
    fn hangup_requires_a_whole_command() {
        for command in ["¡Cuelga!", "Cuelga la llamada.", "Hang up."] {
            assert!(is_hangup_command(command));
        }
        for text in [
            "No cuelgues.",
            "¿Qué significa la frase «cuelga la llamada»?",
            "Gracias, eso es todo.",
        ] {
            assert!(!is_hangup_command(text));
        }
    }

    #[tokio::test]
    async fn a_spoken_correction_replaces_the_prediction_without_adding_a_turn() {
        use fish::AsrRealtimeEvent::{Committed, EagerEndOfTurn, TurnResumed};
        // Fish emitted this sequence and these transcripts on both clients
        // during the VEL-6 correction test. Isolate just the coordinator.
        let original = "Responde solamente con la palabra azul.";
        let corrected = "Responde solamente con la palabra azul. Mejor di solamente roto.";
        let host = MockCallHost::new();
        let (ctrl, _ctrl_rx) = mpsc::channel(8);
        let (input, mut asr) = mpsc::channel(8);
        let (done, mut playback) = mpsc::unbounded_channel();
        let (_events, mut lifecycle) = broadcast::channel(8);
        let (_interrupt, mut interrupts) = mpsc::channel(8);
        let busy = Arc::new(AtomicBool::new(false));
        let open = Arc::new(AtomicBool::new(false));
        let cancel = CancellationToken::new();
        for event in [
            EagerEndOfTurn {
                text: original.into(),
            },
            TurnResumed,
            EagerEndOfTurn {
                text: corrected.into(),
            },
            Committed {
                text: corrected.into(),
                user_turn: true,
            },
        ] {
            input.try_send(AsrBridgeEvent::Event(event)).unwrap();
        }
        let run = run_call_orchestrator_loop(
            &host,
            "p1".into(),
            true,
            &ctrl,
            &mut asr,
            &done,
            &mut playback,
            &mut lifecycle,
            &mut interrupts,
            &busy,
            &open,
            &cancel,
            CallTimeouts::default(),
        );
        let verify = async {
            while host.asks.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
            assert_eq!(*host.predictions.lock().unwrap(), [original, corrected]);
            assert_eq!(host.asks.lock().unwrap().len(), 1);
            assert_eq!(host.asks.lock().unwrap()[0].question, corrected);
            assert_eq!(
                *host.captions.lock().unwrap(),
                [(corrected.to_owned(), true)]
            );
            assert!(host.spawned_tts.lock().unwrap().is_empty());
        };
        tokio::select! {
            _ = run => panic!("call exited before the corrected turn"),
            _ = verify => {},
            _ = tokio::time::sleep(Duration::from_secs(2)) => panic!("no confirmed turn"),
        }
    }

    #[test]
    fn call_filters_fragments_and_releases_capture_before_the_farewell_drains() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let host = MockCallHost::new();
            let (ctrl, _ctrl_rx) = mpsc::channel(8);
            let (input, mut asr) = mpsc::channel(8);
            let (done, mut playback) = mpsc::unbounded_channel();
            let (events, mut lifecycle) = broadcast::channel(8);
            let (_interrupt, mut interrupts) = mpsc::channel(8);
            let busy = Arc::new(AtomicBool::new(false));
            let open = Arc::new(AtomicBool::new(false));
            let cancel = CancellationToken::new();
            // User-supplied fragments and sign-off. Isolate the orchestrator at
            // the committed transcript and speaker-drained boundaries.
            for text in ["mm", "ss", "p", "Gracias, eso es todo."] {
                input
                    .try_send(AsrBridgeEvent::Event(fish::AsrRealtimeEvent::Committed {
                        text: text.into(),
                        user_turn: true,
                    }))
                    .unwrap();
            }
            let run = run_call_orchestrator_loop(
                &host,
                "p1".into(),
                true,
                &ctrl,
                &mut asr,
                &done,
                &mut playback,
                &mut lifecycle,
                &mut interrupts,
                &busy,
                &open,
                &cancel,
                CallTimeouts::default(),
            );
            tokio::pin!(run);
            let expected = async {
                while host.asks.lock().unwrap().is_empty() {
                    tokio::task::yield_now().await;
                }
                assert_eq!(
                    host.asks.lock().unwrap()[0].question,
                    "Gracias, eso es todo."
                );
                events
                    .send(TurnLifecycle::Complete {
                        id: "turn-1".into(),
                        answer: "¡Que tengas un muy buen día!".into(),
                        end_call: true,
                    })
                    .unwrap();
                while host.snapshot.lock().unwrap().mic_active {
                    tokio::task::yield_now().await;
                }
                let mut tts = host.spawned_tts.lock().unwrap();
                let farewell = tts.last_mut().unwrap();
                assert!(matches!(farewell.rx.try_recv(), Ok(TtsFeed::Text { .. })));
                assert!(matches!(farewell.rx.try_recv(), Ok(TtsFeed::Finish)));
                done.send(TtsTaskEvent::Finished {
                    gen_id: farewell.gen_id,
                    error: None,
                    speaker_failed: false,
                })
                .unwrap();
            };
            tokio::select! {
                _ = &mut run => panic!("ended before playback drained"),
                _ = expected => {}
                _ = tokio::time::sleep(Duration::from_secs(2)) => panic!("no farewell"),
            }
            let exit = tokio::time::timeout(Duration::from_secs(2), run)
                .await
                .unwrap();
            assert!(exit.is_none());
            assert_eq!(host.asks.lock().unwrap().len(), 1);
        });
    }

    #[test]
    fn orchestrator_handles_tool_reset_non_streaming_fallback_and_barge_in() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let host = Arc::new(MockCallHost::new());
            let (asr_ctrl_tx, _asr_ctrl_rx) = mpsc::channel(16);
            let (asr_event_tx, mut asr_event_rx) = mpsc::channel(32);
            let (tts_done_tx, mut tts_done_rx) = mpsc::unbounded_channel();
            let (life_tx, mut life_rx) = broadcast::channel(64);
            let (_int_tx, mut int_rx) = mpsc::channel(8);
            let busy = Arc::new(AtomicBool::new(false));
            let turn_open = Arc::new(AtomicBool::new(false));
            let cancel = CancellationToken::new();

            let h = host.clone();
            let b = busy.clone();
            let to = turn_open.clone();
            let c = cancel.clone();
            let done_tx_for_loop = tts_done_tx.clone();
            let loop_task = tokio::spawn(async move {
                run_call_orchestrator_loop(
                    &*h,
                    "p1".into(),
                    true,
                    &asr_ctrl_tx,
                    &mut asr_event_rx,
                    &done_tx_for_loop,
                    &mut tts_done_rx,
                    &mut life_rx,
                    &mut int_rx,
                    &b,
                    &to,
                    &c,
                    CallTimeouts::default(),
                )
                .await
            });

            // 1. Committed ASR -> Thinking -> preamble Delta -> ToolStarted -> AnswerReset -> final Answer
            asr_event_tx
                .send(AsrBridgeEvent::Event(fish::AsrRealtimeEvent::Committed {
                    text: "Check the release notes".into(),
                    user_turn: true,
                }))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert_eq!(host.asks.lock().unwrap().len(), 1);
            assert!(host.asks.lock().unwrap()[0].voice_mode);
            assert_eq!(host.snapshot.lock().unwrap().phase, VoicePhase::Thinking);

            // Preamble triggers TTS gen 1
            life_tx
                .send(TurnLifecycle::Delta {
                    id: "turn-1".into(),
                    text: "Let me look up the release notes for you right now. ".into(),
                })
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert_eq!(host.spawned_tts.lock().unwrap().len(), 1);
            let gen1_cancel = host.spawned_tts.lock().unwrap()[0].cancel.clone();

            // ToolStarted + AnswerReset cancels gen 1 cleanly
            life_tx
                .send(TurnLifecycle::ToolStarted {
                    id: "turn-1".into(),
                })
                .unwrap();
            tokio::time::sleep(Duration::from_millis(15)).await;
            assert_eq!(host.snapshot.lock().unwrap().phase, VoicePhase::ToolRunning);

            life_tx
                .send(TurnLifecycle::AnswerReset {
                    id: "turn-1".into(),
                })
                .unwrap();
            tokio::time::sleep(Duration::from_millis(15)).await;
            assert!(gen1_cancel.is_cancelled());
            assert_eq!(host.snapshot.lock().unwrap().phase, VoicePhase::Thinking);

            // Non-streaming / ISS-15 Complete (zero deltas after reset) spawns TTS gen 2 with full answer
            life_tx
                .send(TurnLifecycle::Complete {
                    id: "turn-1".into(),
                    end_call: false,
                    answer: "Rust 1.95 shipped today [S1].".into(),
                })
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            {
                let mut spawned = host.spawned_tts.lock().unwrap();
                assert_eq!(spawned.len(), 2);
                assert_eq!(spawned[1].gen_id, 2);
                match spawned[1].rx.try_recv().unwrap() {
                    TtsFeed::Text { text, flush } => {
                        assert_eq!(text, "Rust 1.95 shipped today.");
                        assert!(flush);
                    }
                    _ => panic!("expected TtsFeed::Text"),
                }
                assert!(matches!(spawned[1].rx.try_recv().unwrap(), TtsFeed::Finish));
            }

            // Barge-in UserTurnTaken cancels gen 2 and returns to Listening
            host.speaker_playing.store(true, Ordering::Release);
            asr_event_tx
                .send(AsrBridgeEvent::Event(fish::AsrRealtimeEvent::UserTurnTaken))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(host.spawned_tts.lock().unwrap()[1].cancel.is_cancelled());
            assert_eq!(host.snapshot.lock().unwrap().phase, VoicePhase::Listening);

            cancel.cancel();
            let exit = tokio::time::timeout(Duration::from_secs(2), loop_task)
                .await
                .unwrap()
                .unwrap();
            assert!(exit.is_none());
        });
    }

    #[test]
    fn orchestrator_does_not_spawn_duplicate_tts_or_swallow_error_when_tx_closes() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let host = Arc::new(MockCallHost::new());
            // First spawned TTS drops its receiver immediately (simulating early WS failure before Finished arrives)
            host.drop_next_tts_rx.store(true, Ordering::Release);

            let (asr_ctrl_tx, _asr_ctrl_rx) = mpsc::channel(16);
            let (asr_event_tx, mut asr_event_rx) = mpsc::channel(32);
            let (tts_done_tx, mut tts_done_rx) = mpsc::unbounded_channel();
            let (life_tx, mut life_rx) = broadcast::channel(64);
            let (_int_tx, mut int_rx) = mpsc::channel(8);
            let busy = Arc::new(AtomicBool::new(false));
            let turn_open = Arc::new(AtomicBool::new(false));
            let cancel = CancellationToken::new();

            let h = host.clone();
            let b = busy.clone();
            let to = turn_open.clone();
            let c = cancel.clone();
            let done_tx_for_loop = tts_done_tx.clone();
            let loop_task = tokio::spawn(async move {
                run_call_orchestrator_loop(
                    &*h,
                    "p1".into(),
                    true,
                    &asr_ctrl_tx,
                    &mut asr_event_rx,
                    &done_tx_for_loop,
                    &mut tts_done_rx,
                    &mut life_rx,
                    &mut int_rx,
                    &b,
                    &to,
                    &c,
                    CallTimeouts::default(),
                )
                .await
            });

            asr_event_tx
                .send(AsrBridgeEvent::Event(fish::AsrRealtimeEvent::Committed {
                    text: "Say hello".into(),
                    user_turn: true,
                }))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(15)).await;

            // Two deltas arrive before `TtsTaskEvent::Finished` for gen 1 is delivered
            life_tx
                .send(TurnLifecycle::Delta {
                    id: "turn-1".into(),
                    text: "Hello there, friend! ".into(),
                })
                .unwrap();
            life_tx
                .send(TurnLifecycle::Delta {
                    id: "turn-1".into(),
                    text: "How are you doing today on this fine afternoon? ".into(),
                })
                .unwrap();
            life_tx
                .send(TurnLifecycle::Complete {
                    id: "turn-1".into(),
                    end_call: false,
                    answer: "Hello there, friend! How are you doing today on this fine afternoon?"
                        .into(),
                })
                .unwrap();
            tokio::time::sleep(Duration::from_millis(25)).await;

            // Must NOT have spawned a second TTS session!
            assert!(host.spawned_tts.lock().unwrap().is_empty());

            // Now gen 1's Finished error arrives -> MUST be surfaced (not dropped by stale gen_id!)
            tts_done_tx
                .send(TtsTaskEvent::Finished {
                    gen_id: 1,
                    error: Some(Message::new("error.voice_not_found")),
                    speaker_failed: false,
                })
                .unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;

            {
                let snap = host.snapshot.lock().unwrap();
                assert_eq!(snap.phase, VoicePhase::Listening);
                assert_eq!(snap.error.as_ref().unwrap().key, "error.voice_not_found");
            }

            cancel.cancel();
            let exit = tokio::time::timeout(Duration::from_secs(2), loop_task)
                .await
                .unwrap()
                .unwrap();
            assert!(exit.is_none());
        });
    }

    #[test]
    fn orchestrator_exits_cleanly_on_idle_timeout() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let host = Arc::new(MockCallHost::new());
            let (asr_ctrl_tx, _asr_ctrl_rx) = mpsc::channel(16);
            let (_asr_event_tx, mut asr_event_rx) = mpsc::channel(16);
            let (tts_done_tx, mut tts_done_rx) = mpsc::unbounded_channel();
            let (_life_tx, mut life_rx) = broadcast::channel(16);
            let (_int_tx, mut int_rx) = mpsc::channel(8);
            let busy = Arc::new(AtomicBool::new(false));
            let turn_open = Arc::new(AtomicBool::new(false));
            let cancel = CancellationToken::new();

            let exit = tokio::time::timeout(
                Duration::from_secs(2),
                run_call_orchestrator_loop(
                    &*host,
                    "p1".into(),
                    true,
                    &asr_ctrl_tx,
                    &mut asr_event_rx,
                    &tts_done_tx,
                    &mut tts_done_rx,
                    &mut life_rx,
                    &mut int_rx,
                    &busy,
                    &turn_open,
                    &cancel,
                    CallTimeouts {
                        idle: Duration::from_millis(40),
                        max_session: Duration::from_secs(60),
                        tick: Duration::from_millis(15),
                    },
                ),
            )
            .await
            .unwrap();
            assert_eq!(exit.unwrap().key, "error.audio_idle_timeout");
        });
    }
}
