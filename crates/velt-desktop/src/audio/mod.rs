mod call;
mod dictation;
mod earcon;
mod meter;
mod mic_test;
mod read_aloud;
mod speaker;
mod state;

use crate::VoiceHost;
use crate::audio_io::list_devices;
use state::AudioState;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use velt_core::{
    Error, Result,
    audio::{
        AudioDevices, AudioSettings, VoiceCatalogPage, VoiceEvent, VoiceMode, VoicePhase,
        VoiceSnapshot, audio_http_client, fish,
    },
    locale::Message,
    session::Assistant,
};

pub struct AudioService {
    assistant: Arc<Assistant>,
    client: reqwest::Client,
    next_op_id: AtomicU64,
    state: Mutex<AudioState>,
}

impl AudioService {
    pub fn new(assistant: Arc<Assistant>) -> Result<Self> {
        let audio_cfg = assistant.config.audio_settings();
        Ok(Self {
            assistant,
            client: audio_http_client()?,
            next_op_id: AtomicU64::new(1),
            state: Mutex::new(AudioState::new(VoiceSnapshot {
                model: audio_cfg.tts_model,
                call_engine: audio_cfg.call_engine,
                input_mode: audio_cfg.voice_input_mode,
                dictation_mode: audio_cfg.dictation_mode,
                ..VoiceSnapshot::default()
            })),
        })
    }

    fn alloc_id(&self) -> u64 {
        self.next_op_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn sync_settings(&self, handle: &VoiceHost, settings: &AudioSettings) {
        let mut emit = false;
        {
            let mut st = self.state.lock().unwrap();
            match st.snapshot.mode {
                VoiceMode::Idle => {
                    st.snapshot.model = settings.tts_model;
                    st.snapshot.call_engine = settings.call_engine;
                    st.snapshot.input_mode = settings.voice_input_mode;
                    st.snapshot.dictation_mode = settings.dictation_mode;
                }
                VoiceMode::Call if st.snapshot.model != settings.tts_model => {
                    st.snapshot.model = settings.tts_model;
                    emit = true;
                }
                _ => {}
            }
        }
        if emit {
            self.emit_state(handle);
        }
    }

    pub fn snapshot(&self) -> VoiceSnapshot {
        self.state.lock().unwrap().snapshot.clone()
    }

    pub fn is_mic_active(&self) -> bool {
        self.state.lock().unwrap().is_mic_active()
    }

    pub fn list_devices(&self) -> Result<AudioDevices> {
        list_devices()
    }

    async fn load_fish_key(&self) -> Result<velt_core::config::Secret> {
        let assistant = self.assistant.clone();
        tokio::task::spawn_blocking(move || assistant.config.fish_audio_key())
            .await
            .map_err(|_| Error::message("error.worker"))?
    }

    async fn resolve_fish_key(
        &self,
        draft_key: Option<String>,
        clear_key: bool,
    ) -> Result<velt_core::config::Secret> {
        let assistant = self.assistant.clone();
        tokio::task::spawn_blocking(move || {
            assistant
                .config
                .resolve_fish_audio_key(draft_key.map(velt_core::config::Secret::new), clear_key)
        })
        .await
        .map_err(|_| Error::message("error.worker"))?
    }

    pub async fn test_key(&self, draft_key: Option<String>, clear_key: bool) -> Result<()> {
        let key = self.resolve_fish_key(draft_key, clear_key).await?;
        fish::test_key(&self.client, key.as_str()).await
    }

    pub async fn list_voices(
        &self,
        query: String,
        language: Option<String>,
        self_only: bool,
        licensed_only: bool,
        page: u32,
    ) -> Result<VoiceCatalogPage> {
        let key = self.load_fish_key().await?;
        fish::list_voices(
            &self.client,
            key.as_str(),
            &query,
            language.as_deref(),
            self_only,
            licensed_only,
            page,
        )
        .await
    }

    /// Privacy invariant (`ISS-16`): tear down microphone when Velt panel hides (by default).
    pub fn on_panel_hidden(&self, handle: &VoiceHost) {
        self.stop_mic_test(handle);
        let stop_mic = self.assistant.config.audio_settings().stop_mic_on_hide;
        if !stop_mic {
            return;
        }
        let (active_dict, starting_dict, active_transcribe) = {
            let mut st = self.state.lock().unwrap();
            let active = st.dictation.take();
            let starting = st.dictation_starting.take().map(|(_, tok)| tok);
            let transcribe = st.dictation_transcribe.take().map(|(_, tok)| tok);
            if active.is_some() || starting.is_some() || transcribe.is_some() {
                st.snapshot.mic_active = false;
                st.snapshot.ptt_active = false;
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.status = None;
            }
            (active, starting, transcribe)
        };
        let had_dictation =
            active_dict.is_some() || starting_dict.is_some() || active_transcribe.is_some();
        if let Some(tok) = starting_dict {
            tok.cancel();
        }
        if let Some(tok) = active_transcribe {
            tok.cancel();
        }
        if let Some(active) = active_dict {
            active.cancel.cancel();
            active.stop_after_frames.store(0, Ordering::Release);
        }
        if had_dictation {
            self.emit_state(handle);
            handle.sync_tray();
        }
        // Unconditionally cancels BOTH active and Connecting calls (no-op if none)
        self.stop_voice_call(handle);
    }

    pub fn on_new_chat(&self, handle: &VoiceHost) {
        self.stop_speech(handle);
        self.stop_voice_call(handle);
    }

    pub fn shutdown(&self, handle: &VoiceHost) {
        self.stop_mic_test(handle);
        self.stop_speech(handle);
        self.stop_voice_call(handle);
        let (active, starting, transcribe) = {
            let mut st = self.state.lock().unwrap();
            let active = st.dictation.take();
            let starting = st.dictation_starting.take().map(|(_, tok)| tok);
            let transcribe = st.dictation_transcribe.take().map(|(_, tok)| tok);
            if active.is_some() || starting.is_some() || transcribe.is_some() {
                st.snapshot.mic_active = false;
                st.snapshot.ptt_active = false;
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.status = None;
                st.snapshot.error = None;
            }
            (active, starting, transcribe)
        };
        let had_dictation = active.is_some() || starting.is_some() || transcribe.is_some();
        if let Some(tok) = starting {
            tok.cancel();
        }
        if let Some(tok) = transcribe {
            tok.cancel();
        }
        if let Some(active) = active {
            active.cancel.cancel();
            active.stop_after_frames.store(0, Ordering::Release);
        }
        if had_dictation {
            self.emit_state(handle);
        }
    }

    fn finish_transcribe(
        &self,
        handle: &VoiceHost,
        session_id: u64,
        error: Option<Message>,
    ) -> bool {
        let owned = self
            .state
            .lock()
            .unwrap()
            .finish_transcribe(session_id, error);
        if owned {
            self.emit_state(handle);
        }
        owned
    }

    fn update_state(&self, handle: &VoiceHost, change: impl FnOnce(&mut VoiceSnapshot)) {
        {
            let mut st = self.state.lock().unwrap();
            change(&mut st.snapshot);
        }
        self.emit_state(handle);
    }

    fn emit_state(&self, handle: &VoiceHost) {
        let snapshot = self.snapshot();
        handle.emit(VoiceEvent::State { snapshot });
    }
}

#[cfg(test)]
mod tests {
    use super::call::dsp::CAPTURE_FRAME;
    use crate::audio_io::{CaptureStream, PlaybackStream, list_devices};

    #[test]
    fn audio_device_enumeration_succeeds_safely() {
        match list_devices() {
            Ok(devices) => {
                eprintln!(
                    "Detected audio devices -> permission_denied={}, inputs={}, outputs={}",
                    devices.permission_denied,
                    devices.inputs.len(),
                    devices.outputs.len()
                );
                for dev in &devices.inputs {
                    assert!(!dev.id.is_empty());
                    eprintln!(
                        "  IN : {} ({}) [default={}]",
                        dev.name, dev.id, dev.is_default
                    );
                }
                for dev in &devices.outputs {
                    assert!(!dev.id.is_empty());
                    eprintln!(
                        "  OUT: {} ({}) [default={}]",
                        dev.name, dev.id, dev.is_default
                    );
                }
            }
            Err(err) => {
                // Acceptable on headless CI without PulseAudio/PipeWire running.
                eprintln!(
                    "Audio daemon unavailable in test environment: {:?}",
                    err.0.key
                );
            }
        }
    }

    #[test]
    #[ignore = "opens real audio streams briefly on local audio daemon"]
    fn live_audio_streams_open_and_close_cleanly() {
        let mut cap = CaptureStream::open(None).expect("CaptureStream::open failed");
        let mut frame = [0i16; CAPTURE_FRAME];
        cap.read(&mut frame).expect("CaptureStream::read failed");
        drop(cap);

        let mut play = PlaybackStream::open(None).expect("PlaybackStream::open failed");
        play.write(&[0i16; 480])
            .expect("PlaybackStream::write failed");
        play.flush();
        play.write(&[0i16; 480])
            .expect("PlaybackStream::write failed");
        play.drain();
        drop(play);
        eprintln!("[LIVE] CaptureStream + PlaybackStream open/read/write/flush/drain PASSED!");
    }
}
