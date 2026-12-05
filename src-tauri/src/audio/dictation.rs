use super::{
    AudioService,
    call::dsp::{APM_FRAME, CAPTURE_FRAME, make_agc2_config},
    earcon::{EarconKind, play_earcon_async},
    meter::compute_meter_frame,
    state::{ActiveDictation, ThreadDoneGuard},
};
use crate::audio_io::CaptureStream;
use sonora::{
    AudioProcessing, Config as ApmConfig, StreamConfig as ApmStreamConfig,
    config::{HighPassFilter, NoiseSuppression},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Emitter,
    ipc::{Channel, Response},
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use velt_core::{
    Error, Result,
    audio::{
        CAPTURE_SAMPLE_RATE, DictationMode, DictationResult, MAX_DICTATION_SAMPLES,
        MAX_POST_ROLL_MS, VoiceEvent, VoiceMode, VoicePhase, VoiceSnapshot, fish, wav,
    },
    locale::Message,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AutoStopAction {
    Continue,
    FinishingWarning,
    ResumeSpeaking,
    Finalize,
    CancelNoSpeech,
}

struct AutoStopTracker {
    earcon_grace_frames: usize,
    speech_start_needed: usize,
    silence_target_frames: usize,
    warning_lead_frames: usize,
    no_speech_timeout_frames: usize,
    total_frames: usize,
    consecutive_voice: usize,
    speech_started: bool,
    silence_frames: usize,
    warned_finishing: bool,
}

impl AutoStopTracker {
    fn new(silence_ms: u32, sounds_enabled: bool) -> Self {
        let silence_target_frames = (silence_ms as usize).div_ceil(16).max(50);
        Self {
            earcon_grace_frames: if sounds_enabled { 10 } else { 2 },
            speech_start_needed: 5, // ~80 ms sustained voice
            silence_target_frames,
            warning_lead_frames: 35.min(silence_target_frames / 2), // ~560 ms cue
            no_speech_timeout_frames: 500, // ~8.0 s silence guard if user never speaks
            total_frames: 0,
            consecutive_voice: 0,
            speech_started: false,
            silence_frames: 0,
            warned_finishing: false,
        }
    }

    fn step(&mut self, is_voice: bool) -> AutoStopAction {
        self.total_frames = self.total_frames.saturating_add(1);
        if !self.speech_started {
            if self.total_frames > self.earcon_grace_frames && is_voice {
                self.consecutive_voice = self.consecutive_voice.saturating_add(1);
                if self.consecutive_voice >= self.speech_start_needed {
                    self.speech_started = true;
                    self.silence_frames = 0;
                }
            } else {
                self.consecutive_voice = 0;
            }
            if !self.speech_started && self.total_frames >= self.no_speech_timeout_frames {
                return AutoStopAction::CancelNoSpeech;
            }
            return AutoStopAction::Continue;
        }

        if is_voice {
            self.silence_frames = 0;
            if self.warned_finishing {
                self.warned_finishing = false;
                return AutoStopAction::ResumeSpeaking;
            }
            return AutoStopAction::Continue;
        }

        self.silence_frames = self.silence_frames.saturating_add(1);
        if self.silence_frames >= self.silence_target_frames {
            return AutoStopAction::Finalize;
        }
        if !self.warned_finishing
            && self.silence_frames
                >= self
                    .silence_target_frames
                    .saturating_sub(self.warning_lead_frames)
        {
            self.warned_finishing = true;
            return AutoStopAction::FinishingWarning;
        }
        AutoStopAction::Continue
    }
}

impl AudioService {
    pub fn start_dictation(
        self: &Arc<Self>,
        handle: &AppHandle,
        on_level: Channel<Response>,
        mode_override: Option<DictationMode>,
    ) -> Result<VoiceSnapshot> {
        self.stop_mic_test(handle);
        self.stop_speech(handle);
        let session_id = self.alloc_id();
        let cancel = CancellationToken::new();
        {
            let mut st = self.state.lock().unwrap();
            if st.has_active_voice_session() {
                return Err(Error::message("error.voice_busy"));
            }
            st.dictation_starting = Some((session_id, cancel.clone()));
        }

        let clear_starting = |svc: &AudioService| {
            let mut st = svc.state.lock().unwrap();
            if st
                .dictation_starting
                .as_ref()
                .is_some_and(|(id, _)| *id == session_id)
            {
                st.dictation_starting = None;
            }
        };

        // Fail fast if Fish Audio API key is missing!
        if let Err(err) = self.assistant.config.fish_audio_key() {
            clear_starting(self);
            return Err(err);
        }
        let settings = self.assistant.config.audio_settings();
        let active_mode = mode_override.unwrap_or(settings.dictation_mode);
        let mut capture = match CaptureStream::open(settings.input_device.as_deref()) {
            Ok(cap) => cap,
            Err(err) => {
                clear_starting(self);
                return Err(err);
            }
        };
        if cancel.is_cancelled() {
            drop(capture);
            clear_starting(self);
            return Ok(self.snapshot());
        }

        let stop_after_frames = Arc::new(AtomicU32::new(u32::MAX));
        let samples = Arc::new(Mutex::new(Vec::<i16>::with_capacity(
            CAPTURE_SAMPLE_RATE as usize * 15,
        )));
        let (done_tx, done_rx) = watch::channel(false);

        // Commit st.dictation BEFORE spawning the capture thread so an immediate capture.read()
        // failure can never race ahead of commit and leave a dead VoicePhase::Recording session.
        let committed = self.state.lock().unwrap().commit_dictation(
            ActiveDictation {
                id: session_id,
                cancel: cancel.clone(),
                stop_after_frames: stop_after_frames.clone(),
                samples: samples.clone(),
                done_rx,
            },
            &settings,
            active_mode,
        );
        if !committed {
            drop(capture);
            crate::tray::sync_tray_menu(handle);
            return Ok(self.snapshot());
        }

        let t_cancel = cancel.clone();
        let t_stop_after = stop_after_frames.clone();
        let t_samples = samples;
        let t_service = self.clone();
        let t_handle = handle.clone();
        let enable_dsp = settings.echo_cancellation;
        let auto_stop_enabled = active_mode == DictationMode::AutoStop;
        let silence_ms = settings.dictation_silence_ms;
        let sounds_enabled = settings.dictation_sounds;

        let spawned = std::thread::Builder::new()
            .name("velt-dictation".into())
            .spawn(move || {
                let done_guard = ThreadDoneGuard(done_tx);
                let mut apm = if enable_dsp {
                    let cfg = ApmConfig {
                        echo_canceller: None,
                        noise_suppression: Some(NoiseSuppression::default()),
                        gain_controller2: Some(make_agc2_config()),
                        high_pass_filter: Some(HighPassFilter::default()),
                        ..Default::default()
                    };
                    Some(
                        AudioProcessing::builder()
                            .config(cfg)
                            .capture_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
                            .render_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
                            .build(),
                    )
                } else {
                    None
                };

                let mut vad = earshot::Detector::default_boxed();
                let mut auto_tracker = auto_stop_enabled
                    .then(|| AutoStopTracker::new(silence_ms, sounds_enabled));
                let mut raw_frame = [0i16; CAPTURE_FRAME];
                let mut apm_in = Vec::<i16>::with_capacity(512);
                let mut apm_out = Vec::<i16>::with_capacity(512);
                let mut cap_out = [0i16; APM_FRAME];
                let mut proc_frame = [0i16; CAPTURE_FRAME];
                let mut last_meter = Instant::now();
                let mut post_roll_remaining: Option<u32> = None;
                let mut auto_finalize = false;
                let mut auto_cancel_no_speech = false;
                let mut capture_error: Option<Message> = None;

                while !t_cancel.is_cancelled() {
                    if let Err(err) = capture.read(&mut raw_frame) {
                        capture_error = Some(err.0);
                        break;
                    }
                    if let Some(ref mut proc) = apm {
                        apm_in.extend_from_slice(&raw_frame);
                        while apm_in.len() >= APM_FRAME {
                            let src: Vec<i16> = apm_in.drain(..APM_FRAME).collect();
                            if proc.process_capture_i16(&src, &mut cap_out).is_ok() {
                                apm_out.extend_from_slice(&cap_out);
                            } else {
                                apm_out.extend_from_slice(&src);
                            }
                        }
                    } else {
                        apm_out.extend_from_slice(&raw_frame);
                    }

                    let mut reached_cap = false;
                    while apm_out.len() >= CAPTURE_FRAME {
                        for (dst, val) in proc_frame.iter_mut().zip(apm_out.drain(..CAPTURE_FRAME))
                        {
                            *dst = val;
                        }
                        let voice = vad.predict(proc_frame).is_voice();
                        {
                            let mut buf = t_samples.lock().unwrap();
                            if buf.len() + proc_frame.len() > MAX_DICTATION_SAMPLES {
                                reached_cap = true;
                                break;
                            }
                            buf.extend_from_slice(&proc_frame);
                        }
                        if last_meter.elapsed() >= Duration::from_millis(33) {
                            last_meter = Instant::now();
                            let meter = compute_meter_frame(1, voice, &proc_frame);
                            let _ = on_level.send(Response::new(meter.to_vec()));
                        }

                        if post_roll_remaining.is_none()
                            && let Some(ref mut tracker) = auto_tracker
                        {
                            match tracker.step(voice) {
                                AutoStopAction::Continue => {}
                                AutoStopAction::FinishingWarning => {
                                    t_service.update_state(&t_handle, |snap| {
                                        if snap.mode == VoiceMode::Dictation
                                            && snap.phase == VoicePhase::Recording
                                        {
                                            snap.status =
                                                Some(Message::new("voice.auto_stopping"));
                                        }
                                    });
                                }
                                AutoStopAction::ResumeSpeaking => {
                                    t_service.update_state(&t_handle, |snap| {
                                        if snap.mode == VoiceMode::Dictation
                                            && snap.phase == VoicePhase::Recording
                                        {
                                            snap.status =
                                                Some(Message::new("voice.state_recording"));
                                        }
                                    });
                                }
                                AutoStopAction::Finalize => {
                                    auto_finalize = true;
                                    break;
                                }
                                AutoStopAction::CancelNoSpeech => {
                                    auto_cancel_no_speech = true;
                                    break;
                                }
                            }
                        }
                    }

                    if reached_cap {
                        auto_finalize = true;
                        break;
                    }
                    if auto_finalize || auto_cancel_no_speech {
                        break;
                    }

                    // Check external stop request (with optional post-roll tail for PTT)
                    let target = t_stop_after.load(Ordering::Acquire);
                    if target != u32::MAX {
                        let rem = post_roll_remaining.get_or_insert(target);
                        if *rem == 0 {
                            break;
                        }
                        *rem -= 1;
                    }
                }
                drop(capture);
                drop(done_guard);

                if !t_cancel.is_cancelled() {
                    if let Some(err_msg) = capture_error {
                        let svc = t_service.clone();
                        let h = t_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            svc.fail_dictation(h, session_id, err_msg);
                        });
                    } else if auto_cancel_no_speech {
                        let svc = t_service.clone();
                        let h = t_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            svc.cancel_auto_dictation(
                                h,
                                session_id,
                                Some(Message::new("voice.auto_stop_no_speech")),
                            );
                        });
                    } else if auto_finalize {
                        let svc = t_service.clone();
                        let h = t_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            svc.finalize_auto_dictation(h, session_id).await;
                        });
                    }
                }
            });

        if spawned.is_err() {
            cancel.cancel();
            stop_after_frames.store(0, Ordering::Release);
            let rolled_back = self
                .state
                .lock()
                .unwrap()
                .fail_dictation(session_id, Message::new("error.audio_device"))
                .is_some();
            if rolled_back {
                self.emit_state(handle);
                crate::tray::sync_tray_menu(handle);
            }
            return Err(Error::message("error.audio_device"));
        }

        let still_active = self
            .state
            .lock()
            .unwrap()
            .dictation
            .as_ref()
            .is_some_and(|d| d.id == session_id);
        if still_active {
            play_earcon_async(
                settings.output_device.clone(),
                settings.dictation_sounds,
                EarconKind::Start,
            );
        }
        self.emit_state(handle);
        crate::tray::sync_tray_menu(handle);
        Ok(self.snapshot())
    }

    pub async fn stop_dictation(
        self: &Arc<Self>,
        handle: &AppHandle,
        cancel: bool,
        post_roll_ms: Option<u32>,
        silent: Option<bool>,
    ) -> Result<DictationResult> {
        let settings = self.assistant.config.audio_settings();
        let play_sound = settings.dictation_sounds && !silent.unwrap_or(false);

        if cancel {
            let (active, starting_tok, transcribe_tok) = {
                let mut st = self.state.lock().unwrap();
                let active = st.dictation.take();
                let starting_tok = st.dictation_starting.take().map(|(_, tok)| tok);
                let transcribe_tok = st.dictation_transcribe.take().map(|(_, tok)| tok);
                if active.is_some() || starting_tok.is_some() || transcribe_tok.is_some() {
                    st.snapshot.mic_active = false;
                    st.snapshot.ptt_active = false;
                    st.snapshot.mode = VoiceMode::Idle;
                    st.snapshot.phase = VoicePhase::Idle;
                    st.snapshot.status = None;
                    st.snapshot.error = None;
                }
                (active, starting_tok, transcribe_tok)
            };
            if let Some(tok) = starting_tok {
                tok.cancel();
            }
            if let Some(tok) = transcribe_tok {
                tok.cancel();
            }
            if let Some(mut active) = active {
                active.cancel.cancel();
                active.stop_after_frames.store(0, Ordering::Release);
                let _ = active.done_rx.wait_for(|&done| done).await;
            }
            play_earcon_async(
                settings.output_device.clone(),
                play_sound,
                EarconKind::Cancel,
            );
            self.emit_state(handle);
            crate::tray::sync_tray_menu(handle);
            return Ok(DictationResult {
                text: String::new(),
                auto_send: false,
                cancelled: true,
            });
        }

        let active = {
            let mut st = self.state.lock().unwrap();
            let active = st.dictation.take();
            if let Some(ref act) = active {
                st.dictation_transcribe = Some((act.id, act.cancel.clone()));
                st.snapshot.mic_active = false;
                st.snapshot.ptt_active = false;
                st.snapshot.phase = VoicePhase::Transcribing;
                st.snapshot.status = Some(Message::new("voice.state_transcribing"));
            }
            active
        };
        self.emit_state(handle);
        crate::tray::sync_tray_menu(handle);

        let Some(mut active) = active else {
            return Ok(DictationResult {
                text: String::new(),
                auto_send: false,
                cancelled: true,
            });
        };

        play_earcon_async(settings.output_device.clone(), play_sound, EarconKind::Stop);

        let clamped_ms = post_roll_ms.unwrap_or(0).min(MAX_POST_ROLL_MS);
        let post_frames = if clamped_ms == 0 {
            0
        } else {
            (clamped_ms as usize).div_ceil(16) as u32
        };
        active
            .stop_after_frames
            .store(post_frames, Ordering::Release);

        let _ = active.done_rx.wait_for(|&done| done).await;

        self.transcribe_dictation_session(handle, active.id, active.cancel, active.samples)
            .await
    }

    async fn transcribe_dictation_session(
        self: &Arc<Self>,
        handle: &AppHandle,
        session_id: u64,
        cancel: CancellationToken,
        samples: Arc<Mutex<Vec<i16>>>,
    ) -> Result<DictationResult> {
        let cancelled_result = || {
            Ok(DictationResult {
                text: String::new(),
                auto_send: false,
                cancelled: true,
            })
        };

        if cancel.is_cancelled() {
            self.finish_transcribe(handle, session_id, None);
            return cancelled_result();
        }

        let pcm = {
            let mut guard = samples.lock().unwrap();
            std::mem::take(&mut *guard)
        };
        if pcm.is_empty() || pcm.iter().all(|&s| s == 0) {
            let err = Error::message("error.audio_empty");
            if !self.finish_transcribe(handle, session_id, Some(err.0.clone())) {
                return cancelled_result();
            }
            return Err(err);
        }

        let settings = self.assistant.config.audio_settings();
        let key = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                self.finish_transcribe(handle, session_id, None);
                return cancelled_result();
            }
            res = self.load_fish_key() => match res {
                Ok(key) => key,
                Err(err) => {
                    if !self.finish_transcribe(handle, session_id, Some(err.0.clone())) {
                        return cancelled_result();
                    }
                    return Err(err);
                }
            },
        };

        let transcribe_res = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                self.finish_transcribe(handle, session_id, None);
                return cancelled_result();
            }
            res = async {
                let wav_bytes = wav::encode_pcm16_wav(&pcm, CAPTURE_SAMPLE_RATE)?;
                fish::transcribe_wav(
                    &self.client,
                    key.as_str(),
                    wav_bytes,
                    settings.stt_language.as_deref(),
                )
                .await
            } => res,
        };

        if cancel.is_cancelled() {
            self.finish_transcribe(handle, session_id, None);
            return cancelled_result();
        }

        match transcribe_res {
            Ok(text) if text.trim().is_empty() => {
                let err = Error::message("error.audio_empty");
                if !self.finish_transcribe(handle, session_id, Some(err.0.clone())) {
                    return cancelled_result();
                }
                Err(err)
            }
            Ok(text) => {
                if !self.finish_transcribe(handle, session_id, None) {
                    return cancelled_result();
                }
                Ok(DictationResult {
                    text,
                    auto_send: settings.auto_send_dictation,
                    cancelled: false,
                })
            }
            Err(err) => {
                if !self.finish_transcribe(handle, session_id, Some(err.0.clone())) {
                    return cancelled_result();
                }
                Err(err)
            }
        }
    }

    async fn finalize_auto_dictation(self: Arc<Self>, handle: AppHandle, session_id: u64) {
        let active = {
            let mut st = self.state.lock().unwrap();
            let matches = st.dictation.as_ref().is_some_and(|d| d.id == session_id);
            if !matches {
                return;
            }
            let active = st.dictation.take();
            if let Some(ref act) = active {
                st.dictation_transcribe = Some((act.id, act.cancel.clone()));
                st.snapshot.mic_active = false;
                st.snapshot.ptt_active = false;
                st.snapshot.phase = VoicePhase::Transcribing;
                st.snapshot.status = Some(Message::new("voice.state_transcribing"));
            }
            active
        };
        let Some(active) = active else {
            return;
        };
        let settings = self.assistant.config.audio_settings();
        play_earcon_async(
            settings.output_device.clone(),
            settings.dictation_sounds,
            EarconKind::Stop,
        );
        self.emit_state(&handle);
        crate::tray::sync_tray_menu(&handle);

        match self
            .transcribe_dictation_session(&handle, active.id, active.cancel, active.samples)
            .await
        {
            Ok(result) if !result.cancelled && !result.text.is_empty() => {
                let _ = handle.emit_to(
                    "main",
                    "voice-event",
                    VoiceEvent::DictationComplete {
                        text: result.text,
                        auto_send: result.auto_send,
                    },
                );
            }
            Ok(_) | Err(_) => {}
        }
    }

    fn cancel_auto_dictation(&self, handle: AppHandle, session_id: u64, reason: Option<Message>) {
        let active = {
            let mut st = self.state.lock().unwrap();
            if st.dictation.as_ref().is_none_or(|d| d.id != session_id) {
                return;
            }
            let active = st.dictation.take();
            st.snapshot.mic_active = false;
            st.snapshot.ptt_active = false;
            st.snapshot.mode = VoiceMode::Idle;
            st.snapshot.phase = VoicePhase::Idle;
            st.snapshot.status = None;
            st.snapshot.error = None;
            active
        };
        if let Some(active) = active {
            active.cancel.cancel();
        }
        let settings = self.assistant.config.audio_settings();
        play_earcon_async(
            settings.output_device.clone(),
            settings.dictation_sounds,
            EarconKind::Cancel,
        );
        self.emit_state(&handle);
        crate::tray::sync_tray_menu(&handle);
        let _ = handle.emit_to("main", "voice-event", VoiceEvent::DictationCancelled { reason });
    }

    fn fail_dictation(&self, handle: AppHandle, session_id: u64, error: Message) {
        let Some(active) = self.state.lock().unwrap().fail_dictation(session_id, error) else {
            return;
        };
        active.cancel.cancel();
        self.emit_state(&handle);
        crate::tray::sync_tray_menu(&handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_stop_tracker_handles_earcon_grace_warning_resume_and_finalize() {
        let mut tracker = AutoStopTracker::new(1200, true);
        // Voice frames during initial earcon grace (frames 1..=10) should not start speech
        for _ in 0..10 {
            assert_eq!(tracker.step(true), AutoStopAction::Continue);
        }
        assert!(!tracker.speech_started);
        // Sustained speech starts speech_started
        for _ in 0..5 {
            assert_eq!(tracker.step(true), AutoStopAction::Continue);
        }
        assert!(tracker.speech_started);
        // Silence triggers FinishingWarning before Finalize
        let mut saw_warning = false;
        for _ in 0..50 {
            match tracker.step(false) {
                AutoStopAction::FinishingWarning => {
                    saw_warning = true;
                    break;
                }
                AutoStopAction::Continue => {}
                other => panic!("unexpected action before warning: {other:?}"),
            }
        }
        assert!(saw_warning);
        // Resuming speech cancels the warning cleanly
        assert_eq!(tracker.step(true), AutoStopAction::ResumeSpeaking);
        // Full silence pause eventually triggers Finalize
        let mut finalized = false;
        for _ in 0..100 {
            if tracker.step(false) == AutoStopAction::Finalize {
                finalized = true;
                break;
            }
        }
        assert!(finalized);
    }

    #[test]
    fn auto_stop_tracker_cancels_when_user_never_speaks() {
        let mut tracker = AutoStopTracker::new(1800, false);
        let mut cancelled = false;
        for _ in 0..600 {
            if tracker.step(false) == AutoStopAction::CancelNoSpeech {
                cancelled = true;
                break;
            }
        }
        assert!(cancelled);
    }
}
