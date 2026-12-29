mod asr;
pub(in crate::audio) mod dsp;
mod duplex;
mod orchestrator;
mod tts;

use super::{
    AudioService,
    speaker::SpeakerHandle,
    state::{ActiveCall, CallInterrupt, ConnectingCall, pack_call_mode, unpack_call_mode},
};
use crate::audio_io::CaptureStream;
use crate::{LevelSink, VoiceHost};
use asr::{AsrInputMsg, close_asr_ws_gracefully};
use dsp::run_call_capture_dsp;
use ringbuf::{HeapRb, traits::Split};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use velt_core::{
    Error, Result,
    audio::{
        CallEngine, PLAYBACK_SAMPLE_RATE, VoiceEvent, VoiceInputMode, VoiceMode, VoicePhase,
        VoiceSnapshot, fish,
    },
    locale::Message,
};

enum Connection {
    Cascade(fish::FishWsStream),
    Duplex(fish::duplex::Session),
}

impl Connection {
    fn abandon(self) {
        tokio::spawn(async move {
            match self {
                Self::Cascade(ws) => close_asr_ws_gracefully(ws).await,
                Self::Duplex(mut session) => {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_millis(300),
                        session.ws.close(None),
                    )
                    .await;
                }
            }
        });
    }
}

impl AudioService {
    fn fail_connecting_call(&self, attempt_id: u64, handle: &VoiceHost, error: Message) {
        let matched = {
            let mut st = self.state.lock().unwrap();
            let same = st
                .call_connecting
                .as_ref()
                .is_some_and(|c| c.id == attempt_id);
            if same {
                st.call_connecting = None;
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Error;
                st.snapshot.mic_active = false;
                st.snapshot.muted = false;
                st.snapshot.ptt_active = false;
                st.snapshot.turn_id = None;
                st.snapshot.status = None;
                st.snapshot.error = Some(error);
            }
            same
        };
        if matched {
            self.emit_state(handle);
            handle.sync_tray();
        }
    }

    pub async fn start_voice_call(
        self: &Arc<Self>,
        handle: &VoiceHost,
        profile_id: String,
        on_level: LevelSink,
    ) -> Result<VoiceSnapshot> {
        // Validate chat profile before mutating audio state
        let _ = self.assistant.config.profile(&profile_id)?;
        let settings = self.assistant.config.audio_settings();
        self.stop_mic_test(handle);
        self.stop_speech(handle);

        let attempt_id = self.alloc_id();
        let cancel = CancellationToken::new();
        {
            let mut st = self.state.lock().unwrap();
            if st.has_active_voice_session() {
                return Err(Error::message("error.voice_busy"));
            }
            st.call_connecting = Some(ConnectingCall {
                id: attempt_id,
                cancel: cancel.clone(),
            });
            st.snapshot = VoiceSnapshot {
                mode: VoiceMode::Call,
                phase: VoicePhase::Connecting,
                model: settings.tts_model,
                call_engine: settings.call_engine,
                input_mode: settings.voice_input_mode,
                dictation_mode: settings.dictation_mode,
                turn_id: None,
                mic_active: false,
                muted: false,
                ptt_active: false,
                status: Some(Message::new("voice.state_connecting")),
                error: None,
            };
        }
        self.emit_state(handle);
        handle.sync_tray();

        // Load Fish Audio API key (cancellable while Connecting)
        let key = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(self.snapshot()),
            res = self.load_fish_key() => match res {
                Ok(key) => key,
                Err(err) => {
                    self.fail_connecting_call(attempt_id, handle, err.0.clone());
                    return Err(err);
                }
            }
        };

        // Wait for the selected engine before opening the microphone.
        let initial_mode = settings.voice_input_mode;
        let duplex = settings.call_engine == CallEngine::Live3;
        let connect = async {
            if duplex {
                fish::duplex::connect(&key, self.assistant.config.language())
                    .await
                    .map(Connection::Duplex)
            } else {
                fish::connect_asr_realtime(&key, initial_mode == VoiceInputMode::PushToTalk)
                    .await
                    .map(Connection::Cascade)
            }
        };
        let connection = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(self.snapshot()),
            res = connect => match res {
                Ok(ws) => ws,
                Err(err) => {
                    self.fail_connecting_call(attempt_id, handle, err.0.clone());
                    return Err(err);
                }
            }
        };

        // Open capture FIRST then playback on a blocking thread so Bluetooth headsets switch to HFP
        // before querying output format (ISS-13), without stalling Tokio worker threads.
        let in_dev = settings.input_device.clone();
        let out_dev = settings.output_device.clone();
        let level_for_spk = on_level.clone();
        let io_res = tokio::task::spawn_blocking(move || {
            let capture = CaptureStream::open(in_dev.as_deref())?;
            let capture_latency_ms = capture.latency_ms();
            // Shared AEC3 render-reference ring buffer (24 kHz mono i16, 500 ms capacity)
            let render_rb = HeapRb::<i16>::new(PLAYBACK_SAMPLE_RATE as usize / 2);
            let (render_prod, render_cons) = render_rb.split();
            let render_clear = Arc::new(AtomicBool::new(false));
            let speaker = match SpeakerHandle::spawn(
                out_dev,
                Some(render_prod),
                Some(render_clear.clone()),
                Some(level_for_spk),
            ) {
                Ok(s) => Arc::new(s),
                Err(err) => {
                    drop(capture);
                    return Err(err);
                }
            };
            Ok((
                capture,
                capture_latency_ms,
                speaker,
                render_cons,
                render_clear,
            ))
        })
        .await
        .map_err(|_| Error::message("error.worker"));

        let (capture, capture_latency_ms, speaker, render_cons, render_clear) = match io_res {
            Ok(Ok(tuple)) => tuple,
            Ok(Err(err)) | Err(err) => {
                connection.abandon();
                self.fail_connecting_call(attempt_id, handle, err.0.clone());
                return Err(err);
            }
        };

        let muted = Arc::new(AtomicBool::new(false));
        let ptt_active = Arc::new(AtomicBool::new(false));
        let mode_state = Arc::new(AtomicU64::new(pack_call_mode(0, initial_mode)));
        let (mode_tx, mode_rx) = watch::channel((0u64, initial_mode));
        let (interrupt_tx, interrupt_rx) = mpsc::channel::<CallInterrupt>(16);

        // Commit Connecting -> ActiveCall atomically ONLY if still the active connecting attempt
        let committed = {
            let mut st = self.state.lock().unwrap();
            let valid = st
                .call_connecting
                .as_ref()
                .is_some_and(|c| c.id == attempt_id)
                && !cancel.is_cancelled();
            if valid {
                st.call_connecting = None;
                st.call = Some(ActiveCall {
                    cancel: cancel.clone(),
                    muted: muted.clone(),
                    ptt_active: ptt_active.clone(),
                    mode_state: mode_state.clone(),
                    mode_tx,
                    speaker: speaker.clone(),
                    interrupt_tx: interrupt_tx.clone(),
                });
                st.snapshot = VoiceSnapshot {
                    mode: VoiceMode::Call,
                    phase: VoicePhase::Listening,
                    model: settings.tts_model,
                    call_engine: settings.call_engine,
                    input_mode: initial_mode,
                    dictation_mode: settings.dictation_mode,
                    turn_id: None,
                    mic_active: true,
                    muted: false,
                    ptt_active: false,
                    status: Some(Message::new("voice.state_listening")),
                    error: None,
                };
                true
            } else {
                if st
                    .call_connecting
                    .as_ref()
                    .is_some_and(|c| c.id == attempt_id)
                {
                    st.call_connecting = None;
                }
                false
            }
        };

        if !committed {
            // Cancelled during hardware stream open — tear down immediately with zero hot-mic leak
            drop(capture);
            speaker.shutdown();
            connection.abandon();
            return Ok(self.snapshot());
        }

        // Spawn Capture + DSP (`sonora` AEC3 + NS + AGC2 + `earshot` VAD) thread; roll back on Err
        let (asr_input_tx, asr_input_rx) = mpsc::channel::<AsrInputMsg>(64);
        let assistant_busy = Arc::new(AtomicBool::new(false));
        // True while Fish holds a user turn open (speech heard, not yet committed)
        let asr_turn_open = Arc::new(AtomicBool::new(false));
        // A terminal tool can release the microphone while the farewell still plays.
        let capture_cancel = cancel.child_token();
        let dsp_cancel = capture_cancel.clone();
        let dsp_muted = muted.clone();
        let dsp_ptt = ptt_active.clone();
        let dsp_mode = mode_state.clone();
        let dsp_speaker = speaker.clone();
        let dsp_assistant_busy = assistant_busy.clone();
        let dsp_asr_turn_open = asr_turn_open.clone();
        let dsp_interrupt = interrupt_tx.clone();
        let enable_aec = settings.echo_cancellation;
        let enable_barge_in = settings.barge_in;

        if std::thread::Builder::new()
            .name("velt-call-dsp".into())
            .spawn(move || {
                run_call_capture_dsp(
                    capture,
                    capture_latency_ms,
                    render_cons,
                    render_clear,
                    dsp_cancel,
                    dsp_muted,
                    dsp_ptt,
                    dsp_mode,
                    dsp_speaker,
                    dsp_assistant_busy,
                    dsp_asr_turn_open,
                    dsp_interrupt,
                    asr_input_tx,
                    on_level,
                    enable_aec,
                    enable_barge_in,
                    duplex,
                );
            })
            .is_err()
        {
            cancel.cancel();
            speaker.shutdown();
            connection.abandon();
            {
                let mut st = self.state.lock().unwrap();
                if st
                    .call
                    .as_ref()
                    .is_some_and(|c| Arc::ptr_eq(&c.speaker, &speaker))
                {
                    st.call = None;
                    st.snapshot.mode = VoiceMode::Idle;
                    st.snapshot.phase = VoicePhase::Error;
                    st.snapshot.mic_active = false;
                    st.snapshot.muted = false;
                    st.snapshot.ptt_active = false;
                    st.snapshot.status = None;
                    st.snapshot.error = Some(Message::new("error.audio_device"));
                }
            }
            self.emit_state(handle);
            handle.sync_tray();
            return Err(Error::message("error.audio_device"));
        }

        self.emit_state(handle);
        handle.sync_tray();

        // Spawn Async Call Orchestrator
        let service = self.clone();
        let app_handle = handle.clone();
        tokio::spawn(async move {
            let asr_ws = match connection {
                Connection::Duplex(session) => {
                    drop(key);
                    service
                        .run_duplex_call(
                            app_handle,
                            profile_id,
                            session,
                            asr_input_rx,
                            mode_rx,
                            interrupt_rx,
                            speaker,
                            muted,
                            assistant_busy,
                            capture_cancel,
                            cancel,
                        )
                        .await;
                    return;
                }
                Connection::Cascade(ws) => ws,
            };
            service
                .run_call_orchestrator(
                    app_handle,
                    profile_id,
                    key.as_str().to_owned(),
                    enable_barge_in,
                    initial_mode,
                    asr_ws,
                    asr_input_rx,
                    mode_rx,
                    interrupt_rx,
                    speaker,
                    assistant_busy,
                    asr_turn_open,
                    capture_cancel,
                    cancel,
                )
                .await;
        });

        Ok(self.snapshot())
    }

    pub fn stop_voice_call(&self, handle: &VoiceHost) -> VoiceSnapshot {
        let mut had_active = false;
        let mut had_any = false;
        {
            let mut st = self.state.lock().unwrap();
            if let Some(connecting) = st.call_connecting.take() {
                connecting.cancel.cancel();
                had_any = true;
            }
            if let Some(call) = st.call.take() {
                call.cancel.cancel();
                call.speaker.interrupt();
                call.speaker.shutdown();
                had_active = true;
                had_any = true;
            }
            if had_any {
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.mic_active = false;
                st.snapshot.muted = false;
                st.snapshot.ptt_active = false;
                st.snapshot.turn_id = None;
                st.snapshot.status = None;
                st.snapshot.error = None;
            }
        }
        if had_any {
            if had_active {
                self.assistant.stop();
            }
            self.emit_state(handle);
            handle.sync_tray();
        }
        self.snapshot()
    }

    pub fn set_voice_mute(&self, handle: &VoiceHost, muted: bool) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            if let Some(call) = &st.call {
                call.muted.store(muted, Ordering::Release);
                st.snapshot.muted = muted;
                st.snapshot.error = None;
                if muted && st.snapshot.phase == VoicePhase::Listening {
                    st.snapshot.phase = VoicePhase::Muted;
                    st.snapshot.status = Some(Message::new("voice.state_muted"));
                } else if !muted && st.snapshot.phase == VoicePhase::Muted {
                    st.snapshot.phase = VoicePhase::Listening;
                    st.snapshot.status = Some(Message::new("voice.state_listening"));
                }
                changed = true;
            }
        }
        if changed {
            self.emit_state(handle);
        }
        self.snapshot()
    }

    pub fn set_call_input_mode(&self, handle: &VoiceHost, mode: VoiceInputMode) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            if let Some(call) = &st.call {
                let (cur_epoch, cur_mode) =
                    unpack_call_mode(call.mode_state.load(Ordering::Acquire));
                if cur_mode != mode {
                    let next_epoch = cur_epoch.wrapping_add(1);
                    call.mode_state
                        .store(pack_call_mode(next_epoch, mode), Ordering::Release);
                    call.ptt_active.store(false, Ordering::Release);
                    let _ = call.mode_tx.send_replace((next_epoch, mode));
                    st.snapshot.input_mode = mode;
                    st.snapshot.ptt_active = false;
                    st.snapshot.error = None;
                    changed = true;
                }
            }
        }
        if changed {
            handle.emit(VoiceEvent::LiveCaption {
                text: String::new(),
                is_final: true,
            });
            self.emit_state(handle);
        }
        self.snapshot()
    }

    pub fn voice_ptt_press(&self, handle: &VoiceHost) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            let should_update = if let Some(call) = &st.call
                && unpack_call_mode(call.mode_state.load(Ordering::Acquire)).1
                    == VoiceInputMode::PushToTalk
                && !call.muted.load(Ordering::Acquire)
            {
                call.ptt_active.store(true, Ordering::Release);
                if call.speaker.is_playing()
                    || matches!(
                        st.snapshot.phase,
                        VoicePhase::Speaking | VoicePhase::Thinking | VoicePhase::ToolRunning
                    )
                {
                    let _ = call.interrupt_tx.try_send(CallInterrupt::Stop);
                }
                true
            } else {
                false
            };
            if should_update {
                st.snapshot.ptt_active = true;
                changed = true;
            }
        }
        if changed {
            self.emit_state(handle);
        }
        self.snapshot()
    }

    pub fn voice_ptt_release(&self, handle: &VoiceHost) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            let released = if let Some(call) = &st.call
                && call.ptt_active.swap(false, Ordering::AcqRel)
            {
                // DSP capture loop drains a ~224 ms post-roll tail before sending `finalize`
                true
            } else {
                false
            };
            if released {
                st.snapshot.ptt_active = false;
                changed = true;
            }
        }
        if changed {
            self.emit_state(handle);
        }
        self.snapshot()
    }

    pub fn interrupt_voice(&self, handle: &VoiceHost) -> VoiceSnapshot {
        let maybe_tx = {
            let st = self.state.lock().unwrap();
            st.call.as_ref().map(|c| c.interrupt_tx.clone())
        };
        if let Some(tx) = maybe_tx {
            let _ = tx.try_send(CallInterrupt::Stop);
        } else {
            self.stop_speech(handle);
        }
        self.snapshot()
    }
}
