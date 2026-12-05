use super::{
    AudioService, call::dsp::CAPTURE_FRAME, meter::compute_meter_frame, state::MicTestCommit,
};
use crate::audio_io::CaptureStream;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Emitter,
    ipc::{Channel, Response},
};
use velt_core::{Error, Result, audio::VoiceEvent, locale::Message};

impl AudioService {
    pub fn start_mic_test(
        self: &Arc<Self>,
        handle: &AppHandle,
        device: Option<String>,
        on_level: Channel<Response>,
    ) -> Result<bool> {
        let test_id = self.alloc_id();
        {
            let mut st = self.state.lock().unwrap();
            if st.has_active_voice_session() {
                return Err(Error::message("error.voice_busy"));
            }
            if let Some(prev) = st.mic_test.take() {
                prev.stop_flag.store(true, Ordering::Relaxed);
            }
            st.mic_test_starting = Some(test_id);
        }

        let mut capture = match CaptureStream::open(device.as_deref()) {
            Ok(cap) => cap,
            Err(err) => {
                let mut st = self.state.lock().unwrap();
                if st.mic_test_starting == Some(test_id) {
                    st.mic_test_starting = None;
                }
                drop(st);
                crate::tray::sync_tray_menu(handle);
                return Err(err);
            }
        };

        let stop_flag = Arc::new(AtomicBool::new(false));
        // Commit st.mic_test BEFORE spawning the capture thread so an immediate capture.read()
        // failure always finds test_id and clears active state cleanly without leaking.
        // Bind the result first: a guard in a `match` scrutinee lives until the end of the match,
        // and the arms below call `sync_tray_menu`, which locks `self.state` again.
        let commit = self
            .state
            .lock()
            .unwrap()
            .commit_mic_test(test_id, stop_flag.clone());
        match commit {
            MicTestCommit::Committed => {}
            MicTestCommit::Cancelled => {
                drop(capture);
                crate::tray::sync_tray_menu(handle);
                return Ok(false);
            }
            MicTestCommit::Busy => {
                drop(capture);
                crate::tray::sync_tray_menu(handle);
                return Err(Error::message("error.voice_busy"));
            }
        }

        let flag = stop_flag.clone();
        let svc = self.clone();
        let t_handle = handle.clone();
        let spawned = std::thread::Builder::new()
            .name("velt-mic-test".into())
            .spawn(move || {
                let mut vad = earshot::Detector::default_boxed();
                let mut frame = [0i16; CAPTURE_FRAME];
                let mut last_send = Instant::now();
                let mut io_error: Option<Message> = None;
                while !flag.load(Ordering::Relaxed) {
                    if let Err(err) = capture.read(&mut frame) {
                        io_error = Some(err.0);
                        break;
                    }
                    let voice = vad.predict(frame).is_voice();
                    if last_send.elapsed() >= Duration::from_millis(33) {
                        last_send = Instant::now();
                        let meter = compute_meter_frame(1, voice, &frame);
                        if on_level.send(Response::new(meter.to_vec())).is_err() {
                            break;
                        }
                    }
                }
                drop(capture);
                let cleared = svc.state.lock().unwrap().clear_mic_test(test_id);
                if cleared {
                    crate::tray::sync_tray_menu(&t_handle);
                }
                if !flag.load(Ordering::Relaxed) {
                    let _ = t_handle.emit_to(
                        "main",
                        "voice-event",
                        VoiceEvent::MicTestEnded { error: io_error },
                    );
                }
            });

        if spawned.is_err() {
            stop_flag.store(true, Ordering::Relaxed);
            self.state.lock().unwrap().clear_mic_test(test_id);
            crate::tray::sync_tray_menu(handle);
            return Err(Error::message("error.audio_device"));
        }

        crate::tray::sync_tray_menu(handle);
        let still_active = self
            .state
            .lock()
            .unwrap()
            .mic_test
            .as_ref()
            .is_some_and(|m| m.id == test_id);
        Ok(still_active)
    }

    pub fn stop_mic_test(&self, handle: &AppHandle) {
        let (had_active, had_starting) = {
            let mut st = self.state.lock().unwrap();
            let had_starting = st.mic_test_starting.take().is_some();
            let had_active = if let Some(active) = st.mic_test.take() {
                active.stop_flag.store(true, Ordering::Relaxed);
                true
            } else {
                false
            };
            (had_active, had_starting)
        };
        if had_active || had_starting {
            crate::tray::sync_tray_menu(handle);
        }
        if had_active {
            let _ = handle.emit_to(
                "main",
                "voice-event",
                VoiceEvent::MicTestEnded { error: None },
            );
        }
    }
}
