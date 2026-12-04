use crate::audio_io::{CaptureStream, PlaybackStream, list_devices};
use futures_util::{SinkExt, StreamExt};
use ringbuf::{
    HeapRb,
    traits::{Consumer, Producer, Split},
};
use sonora::{
    AudioProcessing, Config as ApmConfig, StreamConfig as ApmStreamConfig,
    config::{EchoCanceller, GainController2, HighPassFilter, NoiseSuppression},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Emitter,
    ipc::{Channel, Response},
};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_util::sync::CancellationToken;
use velt_core::{
    Error, Result,
    audio::{
        AudioDevices, AudioSettings, CAPTURE_SAMPLE_RATE, DictationMode, DictationResult,
        FishTtsModel, MAX_DICTATION_SAMPLES, MAX_POST_ROLL_MS, PLAYBACK_SAMPLE_RATE,
        VOICE_IDLE_TIMEOUT, VOICE_MAX_SESSION, VoiceCatalogPage, VoiceEvent, VoiceInputMode,
        VoiceMode, VoicePhase, VoiceSnapshot, audio_http_client, filter, fish, wav,
    },
    locale::Message,
    session::{Ask, Assistant, TurnLifecycle},
};

const CAPTURE_FRAME: usize = earshot::FRAME_SIZE; // 256 samples = 16 ms @ 16 kHz
const APM_FRAME: usize = 160; // 10 ms @ 16 kHz
const PRE_ROLL_SAMPLES: usize = (CAPTURE_SAMPLE_RATE as usize * 300) / 1000; // 300 ms
const CALL_PTT_POST_ROLL_FRAMES: u32 = 14; // 14 * 16 ms = 224 ms tail on call PTT release

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EarconKind {
    Start,
    Stop,
    Cancel,
}

fn synthesize_earcon(kind: EarconKind) -> Vec<i16> {
    let (duration_ms, f_start, f_end, amplitude) = match kind {
        EarconKind::Start => (55usize, 520.0f32, 680.0f32, 0.09f32),
        EarconKind::Stop => (55usize, 600.0f32, 440.0f32, 0.09f32),
        EarconKind::Cancel => (45usize, 310.0f32, 230.0f32, 0.075f32),
    };
    let rate = PLAYBACK_SAMPLE_RATE as f32;
    let total = (PLAYBACK_SAMPLE_RATE as usize * duration_ms) / 1000;
    let mut out = Vec::with_capacity(total);
    let mut phase = 0.0f32;
    let two_pi = std::f32::consts::TAU;
    for i in 0..total {
        let t = i as f32 / (total.saturating_sub(1).max(1)) as f32;
        // Raised-cosine envelope guarantees zero amplitude at both ends (zero clicks/pops)
        let env = 0.5 * (1.0 - (two_pi * t).cos());
        let freq = f_start + (f_end - f_start) * t;
        phase += two_pi * freq / rate;
        let sample = (phase.sin() * env * amplitude * 32767.0)
            .round()
            .clamp(-32768.0, 32767.0) as i16;
        out.push(sample);
    }
    out
}

fn play_earcon_async(output_device: Option<String>, enabled: bool, kind: EarconKind) {
    if !enabled {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("velt-earcon".into())
        .spawn(move || {
            let Ok(mut stream) = PlaybackStream::open(output_device.as_deref()) else {
                return;
            };
            let pcm = synthesize_earcon(kind);
            if stream.write(&pcm).is_ok() {
                stream.drain();
            }
        });
}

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

enum SpeakerCmd {
    Chunk(u64, Vec<i16>),
    Drain(u64, oneshot::Sender<()>),
    Flush(u64),
}

struct SpeakerHandle {
    tx: mpsc::UnboundedSender<SpeakerCmd>,
    paused: Arc<AtomicBool>,
    ducked: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl SpeakerHandle {
    fn spawn(
        output_device: Option<String>,
        render_tap: Option<ringbuf::HeapProd<i16>>,
        level_channel: Option<Channel<Response>>,
    ) -> Result<Self> {
        let mut stream = PlaybackStream::open(output_device.as_deref())?;
        let (tx, mut rx) = mpsc::unbounded_channel::<SpeakerCmd>();
        let paused = Arc::new(AtomicBool::new(false));
        let ducked = Arc::new(AtomicBool::new(false));
        let epoch = Arc::new(AtomicU64::new(0));
        let active = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));

        let p_paused = paused.clone();
        let p_ducked = ducked.clone();
        let p_epoch = epoch.clone();
        let p_active = active.clone();
        let p_stop = stop.clone();

        std::thread::Builder::new()
            .name("velt-speaker".into())
            .spawn(move || {
                let mut tap = render_tap;
                let mut last_meter = Instant::now();
                let mut gain = 1.0f32;
                let mut work = Vec::<i16>::with_capacity(2048);

                while !p_stop.load(Ordering::Relaxed) {
                    let Some(cmd) = rx.blocking_recv() else {
                        break;
                    };
                    match cmd {
                        SpeakerCmd::Flush(flush_epoch) => {
                            if flush_epoch == p_epoch.load(Ordering::Acquire) {
                                stream.flush();
                                p_active.store(false, Ordering::Release);
                                if let Some(ch) = &level_channel {
                                    let _ = ch.send(Response::new(silence_meter_frame().to_vec()));
                                }
                            }
                        }
                        SpeakerCmd::Drain(drain_epoch, done) => {
                            if drain_epoch == p_epoch.load(Ordering::Acquire) {
                                stream.drain();
                                p_active.store(false, Ordering::Release);
                                if let Some(ch) = &level_channel {
                                    let _ = ch.send(Response::new(silence_meter_frame().to_vec()));
                                }
                            }
                            let _ = done.send(());
                        }
                        SpeakerCmd::Chunk(chunk_epoch, pcm) => {
                            if chunk_epoch != p_epoch.load(Ordering::Acquire)
                                || p_stop.load(Ordering::Relaxed)
                            {
                                continue;
                            }
                            p_active.store(true, Ordering::Release);
                            // Write in 20 ms slices (480 samples @ 24 kHz) for responsive pause/fade/flush
                            for slice in pcm.chunks(480) {
                                while p_paused.load(Ordering::Acquire)
                                    && chunk_epoch == p_epoch.load(Ordering::Acquire)
                                    && !p_stop.load(Ordering::Relaxed)
                                {
                                    std::thread::sleep(Duration::from_millis(15));
                                }
                                if chunk_epoch != p_epoch.load(Ordering::Acquire)
                                    || p_stop.load(Ordering::Relaxed)
                                {
                                    // 10 ms fade-out ramp to prevent click on barge-in
                                    let ramp_len = slice.len().min(240);
                                    work.clear();
                                    for (i, &s) in slice[..ramp_len].iter().enumerate() {
                                        let fade = 1.0 - (i as f32 / ramp_len.max(1) as f32);
                                        work.push((s as f32 * gain * fade).round() as i16);
                                    }
                                    let _ = stream.write(&work);
                                    stream.flush();
                                    p_active.store(false, Ordering::Release);
                                    break;
                                }
                                let target_gain = if p_ducked.load(Ordering::Acquire) {
                                    0.38
                                } else {
                                    1.0
                                };
                                work.clear();
                                for &s in slice {
                                    gain += (target_gain - gain) * 0.02;
                                    work.push((s as f32 * gain).round().clamp(-32768.0, 32767.0) as i16);
                                }
                                if let Some(ref mut prod) = tap {
                                    push_downsampled_24k_to_16k(&work, prod);
                                }
                                if stream.write(&work).is_err() {
                                    break;
                                }
                                if let Some(ch) = &level_channel
                                    && last_meter.elapsed() >= Duration::from_millis(33)
                                {
                                    last_meter = Instant::now();
                                    let frame = compute_meter_frame(2, false, &work);
                                    let _ = ch.send(Response::new(frame.to_vec()));
                                }
                            }
                        }
                    }
                }
                p_active.store(false, Ordering::Release);
            })
            .map_err(|_| Error::message("error.audio_device"))?;

        Ok(Self {
            tx,
            paused,
            ducked,
            epoch,
            active,
            stop,
        })
    }

    fn current_epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    fn push(&self, epoch: u64, pcm: Vec<i16>) -> bool {
        if epoch != self.epoch.load(Ordering::Acquire) || self.stop.load(Ordering::Relaxed) {
            return false;
        }
        self.tx.send(SpeakerCmd::Chunk(epoch, pcm)).is_ok()
    }

    fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    fn set_ducked(&self, ducked: bool) {
        self.ducked.store(ducked, Ordering::Release);
    }

    fn interrupt(&self) {
        let next = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.paused.store(false, Ordering::Release);
        let _ = self.tx.send(SpeakerCmd::Flush(next));
    }

    async fn drain(&self, epoch: u64) {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(SpeakerCmd::Drain(epoch, tx)).is_ok() {
            let _ = rx.await;
        }
    }

    fn is_playing(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        let next = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send(SpeakerCmd::Flush(next));
    }
}

struct ActiveDictation {
    id: u64,
    cancel: CancellationToken,
    /// `u32::MAX` = keep recording; `0` = stop immediately; `N` = capture N post-roll frames then stop.
    stop_after_frames: Arc<AtomicU32>,
    samples: Arc<Mutex<Vec<i16>>>,
    join: Option<std::thread::JoinHandle<()>>,
}

struct ActiveMicTest {
    stop_flag: Arc<AtomicBool>,
}

struct ActiveReadAloud {
    cancel: CancellationToken,
    speaker: Arc<SpeakerHandle>,
    paused: bool,
}

struct ActiveCall {
    cancel: CancellationToken,
    muted: Arc<AtomicBool>,
    ptt_active: Arc<AtomicBool>,
    input_mode: Arc<AtomicU8>, // 0 = HandsFree, 1 = PushToTalk
    speaker: Arc<SpeakerHandle>,
    interrupt_tx: mpsc::Sender<()>,
}

struct AudioState {
    snapshot: VoiceSnapshot,
    mic_test: Option<ActiveMicTest>,
    dictation: Option<ActiveDictation>,
    dictation_transcribe: Option<(u64, CancellationToken)>,
    read_aloud: Option<ActiveReadAloud>,
    call: Option<ActiveCall>,
}

pub struct AudioService {
    assistant: Arc<Assistant>,
    client: reqwest::Client,
    next_dictation_id: AtomicU64,
    state: Mutex<AudioState>,
}

impl AudioService {
    pub fn new(assistant: Arc<Assistant>) -> Result<Self> {
        let audio_cfg = assistant.config.audio_settings();
        Ok(Self {
            assistant,
            client: audio_http_client()?,
            next_dictation_id: AtomicU64::new(1),
            state: Mutex::new(AudioState {
                snapshot: VoiceSnapshot {
                    model: audio_cfg.tts_model,
                    input_mode: audio_cfg.voice_input_mode,
                    dictation_mode: audio_cfg.dictation_mode,
                    ..VoiceSnapshot::default()
                },
                mic_test: None,
                dictation: None,
                dictation_transcribe: None,
                read_aloud: None,
                call: None,
            }),
        })
    }

    pub fn sync_settings(&self, settings: &AudioSettings) {
        let mut st = self.state.lock().unwrap();
        if st.snapshot.mode == VoiceMode::Idle {
            st.snapshot.model = settings.tts_model;
            st.snapshot.input_mode = settings.voice_input_mode;
            st.snapshot.dictation_mode = settings.dictation_mode;
        }
    }

    pub fn snapshot(&self) -> VoiceSnapshot {
        self.state.lock().unwrap().snapshot.clone()
    }

    pub fn is_mic_active(&self) -> bool {
        self.state.lock().unwrap().snapshot.mic_active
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

    pub fn start_mic_test(
        self: &Arc<Self>,
        device: Option<String>,
        on_level: Channel<Response>,
    ) -> Result<()> {
        self.stop_mic_test();
        let mut capture = CaptureStream::open(device.as_deref())?;
        let stop_flag = Arc::new(AtomicBool::new(false));
        let flag = stop_flag.clone();
        std::thread::Builder::new()
            .name("velt-mic-test".into())
            .spawn(move || {
                let mut vad = earshot::Detector::default_boxed();
                let mut frame = [0i16; CAPTURE_FRAME];
                let mut last_send = Instant::now();
                while !flag.load(Ordering::Relaxed) {
                    if capture.read(&mut frame).is_err() {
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
            })
            .map_err(|_| Error::message("error.audio_device"))?;
        self.state.lock().unwrap().mic_test = Some(ActiveMicTest { stop_flag });
        Ok(())
    }

    pub fn stop_mic_test(&self) {
        if let Some(active) = self.state.lock().unwrap().mic_test.take() {
            active.stop_flag.store(true, Ordering::Relaxed);
        }
    }

    pub async fn preview_voice(
        self: &Arc<Self>,
        handle: &AppHandle,
        model: FishTtsModel,
        voice_id: String,
        speed: f32,
    ) -> Result<()> {
        self.stop_speech(handle);
        let key = self.load_fish_key().await?;
        let mut settings = self.assistant.config.audio_settings();
        settings.tts_model = model;
        settings.voice_id = voice_id;
        settings.tts_speed = speed;
        settings.normalize()?;
        let sample = self
            .assistant
            .config
            .language()
            .text("voice.preview_sample")
            .to_owned();
        self.launch_read_aloud(handle, key.as_str().to_owned(), settings, sample, None, None)
    }

    pub async fn speak_turn(
        self: &Arc<Self>,
        handle: &AppHandle,
        turn_id: String,
        on_level: Channel<Response>,
    ) -> Result<VoiceSnapshot> {
        // Stop any existing read-aloud cleanly
        self.stop_speech(handle);
        if self.state.lock().unwrap().call.is_some()
            || self.state.lock().unwrap().dictation.is_some()
            || self.state.lock().unwrap().dictation_transcribe.is_some()
        {
            return Err(Error::message("error.voice_busy"));
        }
        let key = self.load_fish_key().await?;
        let settings = self.assistant.config.audio_settings();
        let raw_answer = self.assistant.turn_answer(&turn_id)?;
        let language = self.assistant.config.language();
        let spoken = filter::prepare_read_aloud(&raw_answer, language, settings.expressive_cues);
        if spoken.trim().is_empty() {
            return Err(Error::message("error.audio_empty_text"));
        }
        self.launch_read_aloud(
            handle,
            key.as_str().to_owned(),
            settings,
            spoken,
            Some(turn_id),
            Some(on_level),
        )?;
        Ok(self.snapshot())
    }

    fn launch_read_aloud(
        self: &Arc<Self>,
        handle: &AppHandle,
        key: String,
        settings: AudioSettings,
        text: String,
        turn_id: Option<String>,
        on_level: Option<Channel<Response>>,
    ) -> Result<()> {
        let speaker = Arc::new(SpeakerHandle::spawn(
            settings.output_device.clone(),
            None,
            on_level,
        )?);
        let cancel = CancellationToken::new();
        {
            let mut st = self.state.lock().unwrap();
            st.read_aloud = Some(ActiveReadAloud {
                cancel: cancel.clone(),
                speaker: speaker.clone(),
                paused: false,
            });
            st.snapshot = VoiceSnapshot {
                mode: VoiceMode::ReadAloud,
                phase: VoicePhase::Loading,
                model: settings.tts_model,
                input_mode: settings.voice_input_mode,
                dictation_mode: settings.dictation_mode,
                turn_id: turn_id.clone(),
                mic_active: false,
                muted: false,
                ptt_active: false,
                status: Some(Message::new("voice.loading")),
                error: None,
            };
        }
        self.emit_state(handle);

        let service = self.clone();
        let app_handle = handle.clone();
        let cancel_clone = cancel.clone();
        tokio::spawn(async move {
            let epoch = speaker.current_epoch();
            let mut started_speaking = false;
            let spk_for_cb = speaker.clone();
            let svc_for_cb = service.clone();
            let h_for_cb = app_handle.clone();
            let result = fish::tts_rest_stream(
                &service.client,
                &key,
                &settings,
                &text,
                &cancel_clone,
                |pcm| {
                    if !started_speaking {
                        started_speaking = true;
                        svc_for_cb.update_state(&h_for_cb, |snap| {
                            if snap.mode == VoiceMode::ReadAloud {
                                snap.phase = VoicePhase::Speaking;
                                snap.status = Some(Message::new("voice.state_speaking"));
                            }
                        });
                    }
                    spk_for_cb.push(epoch, pcm.to_vec())
                },
            )
            .await;

            if !cancel_clone.is_cancelled() && result.is_ok() {
                speaker.drain(epoch).await;
            }
            speaker.shutdown();

            let mut finish_err = None;
            if let Err(err) = result
                && !cancel_clone.is_cancelled()
            {
                finish_err = Some(err.0);
            }
            {
                let mut st = service.state.lock().unwrap();
                let is_same = st
                    .read_aloud
                    .as_ref()
                    .is_some_and(|r| Arc::ptr_eq(&r.speaker, &speaker));
                if is_same {
                    st.read_aloud = None;
                    st.snapshot = VoiceSnapshot {
                        mode: VoiceMode::Idle,
                        phase: if finish_err.is_some() {
                            VoicePhase::Error
                        } else {
                            VoicePhase::Idle
                        },
                        model: settings.tts_model,
                        input_mode: settings.voice_input_mode,
                        dictation_mode: settings.dictation_mode,
                        turn_id: None,
                        mic_active: false,
                        muted: false,
                        ptt_active: false,
                        status: None,
                        error: finish_err,
                    };
                }
            }
            service.emit_state(&app_handle);
        });
        Ok(())
    }

    pub fn toggle_speech_pause(&self, handle: &AppHandle) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            let next_paused = if let Some(ra) = st.read_aloud.as_mut() {
                ra.paused = !ra.paused;
                ra.speaker.set_paused(ra.paused);
                Some(ra.paused)
            } else {
                None
            };
            if let Some(paused) = next_paused {
                st.snapshot.phase = if paused {
                    VoicePhase::Paused
                } else {
                    VoicePhase::Speaking
                };
                st.snapshot.status = Some(Message::new(if paused {
                    "voice.pause"
                } else {
                    "voice.state_speaking"
                }));
                changed = true;
            }
        }
        if changed {
            self.emit_state(handle);
        }
        self.snapshot()
    }

    pub fn stop_speech(&self, handle: &AppHandle) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            if let Some(ra) = st.read_aloud.take() {
                ra.cancel.cancel();
                ra.speaker.interrupt();
                ra.speaker.shutdown();
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.turn_id = None;
                st.snapshot.status = None;
                st.snapshot.error = None;
                changed = true;
            }
        }
        if changed {
            self.emit_state(handle);
        }
        self.snapshot()
    }

    pub fn start_dictation(
        self: &Arc<Self>,
        handle: &AppHandle,
        on_level: Channel<Response>,
        mode_override: Option<DictationMode>,
    ) -> Result<VoiceSnapshot> {
        self.stop_mic_test();
        self.stop_speech(handle);
        {
            let st = self.state.lock().unwrap();
            if st.call.is_some() || st.dictation.is_some() || st.dictation_transcribe.is_some() {
                return Err(Error::message("error.voice_busy"));
            }
        }
        // Fail fast if Fish Audio API key is missing!
        let _ = self.assistant.config.fish_audio_key()?;
        let settings = self.assistant.config.audio_settings();
        let active_mode = mode_override.unwrap_or(settings.dictation_mode);
        let mut capture = CaptureStream::open(settings.input_device.as_deref())?;

        let session_id = self.next_dictation_id.fetch_add(1, Ordering::Relaxed);
        let cancel = CancellationToken::new();
        let stop_after_frames = Arc::new(AtomicU32::new(u32::MAX));
        let samples = Arc::new(Mutex::new(Vec::<i16>::with_capacity(
            CAPTURE_SAMPLE_RATE as usize * 15,
        )));

        let t_cancel = cancel.clone();
        let t_stop_after = stop_after_frames.clone();
        let t_samples = samples.clone();
        let t_service = self.clone();
        let t_handle = handle.clone();
        let enable_dsp = settings.echo_cancellation;
        let auto_stop_enabled = active_mode == DictationMode::AutoStop;
        let silence_ms = settings.dictation_silence_ms;
        let sounds_enabled = settings.dictation_sounds;

        let join = std::thread::Builder::new()
            .name("velt-dictation".into())
            .spawn(move || {
                let mut apm = if enable_dsp {
                    let cfg = ApmConfig {
                        echo_canceller: None,
                        noise_suppression: Some(NoiseSuppression::default()),
                        gain_controller2: Some(GainController2::default()),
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

                while !t_cancel.is_cancelled() {
                    if capture.read(&mut raw_frame).is_err() {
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
                        for (dst, val) in proc_frame.iter_mut().zip(apm_out.drain(..CAPTURE_FRAME)) {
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
                                            snap.status = Some(Message::new("voice.auto_stopping"));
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

                if !t_cancel.is_cancelled() && (auto_finalize || auto_cancel_no_speech) {
                    let svc = t_service.clone();
                    let h = t_handle.clone();
                    if auto_cancel_no_speech {
                        tauri::async_runtime::spawn(async move {
                            svc.cancel_auto_dictation(
                                h,
                                session_id,
                                Some(Message::new("voice.auto_stop_no_speech")),
                            );
                        });
                    } else {
                        tauri::async_runtime::spawn(async move {
                            svc.finalize_auto_dictation(h, session_id).await;
                        });
                    }
                }
            })
            .map_err(|_| Error::message("error.audio_device"))?;

        {
            let mut st = self.state.lock().unwrap();
            st.dictation = Some(ActiveDictation {
                id: session_id,
                cancel,
                stop_after_frames,
                samples,
                join: Some(join),
            });
            st.snapshot = VoiceSnapshot {
                mode: VoiceMode::Dictation,
                phase: VoicePhase::Recording,
                model: settings.tts_model,
                input_mode: settings.voice_input_mode,
                dictation_mode: active_mode,
                turn_id: None,
                mic_active: true,
                muted: false,
                ptt_active: active_mode == DictationMode::PushToTalk,
                status: Some(Message::new(if active_mode == DictationMode::AutoStop {
                    "voice.state_listening_auto"
                } else {
                    "voice.state_recording"
                })),
                error: None,
            };
        }
        play_earcon_async(
            settings.output_device.clone(),
            settings.dictation_sounds,
            EarconKind::Start,
        );
        self.emit_state(handle);
        crate::sync_tray_menu(handle);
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
            let (active, transcribe_tok) = {
                let mut st = self.state.lock().unwrap();
                let active = st.dictation.take();
                let transcribe_tok = st.dictation_transcribe.take().map(|(_, tok)| tok);
                if active.is_some() || transcribe_tok.is_some() {
                    st.snapshot.mic_active = false;
                    st.snapshot.ptt_active = false;
                    st.snapshot.mode = VoiceMode::Idle;
                    st.snapshot.phase = VoicePhase::Idle;
                    st.snapshot.status = None;
                    st.snapshot.error = None;
                }
                (active, transcribe_tok)
            };
            if let Some(tok) = transcribe_tok {
                tok.cancel();
            }
            if let Some(mut active) = active {
                active.cancel.cancel();
                active.stop_after_frames.store(0, Ordering::Release);
                if let Some(join) = active.join.take() {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = join.join();
                    })
                    .await;
                }
            }
            play_earcon_async(settings.output_device.clone(), play_sound, EarconKind::Cancel);
            self.emit_state(handle);
            crate::sync_tray_menu(handle);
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
        crate::sync_tray_menu(handle);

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

        if let Some(join) = active.join.take() {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = join.join();
            })
            .await;
        }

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
        let clear_transcribe = |svc: &AudioService| {
            let mut st = svc.state.lock().unwrap();
            if st
                .dictation_transcribe
                .as_ref()
                .is_some_and(|(id, _)| *id == session_id)
            {
                st.dictation_transcribe = None;
            }
        };

        if cancel.is_cancelled() {
            clear_transcribe(self);
            return Ok(DictationResult {
                text: String::new(),
                auto_send: false,
                cancelled: true,
            });
        }

        let pcm = {
            let mut guard = samples.lock().unwrap();
            std::mem::take(&mut *guard)
        };
        if pcm.is_empty() || pcm.iter().all(|&s| s == 0) {
            clear_transcribe(self);
            self.reset_idle(handle, Some(Message::new("error.audio_empty")));
            return Err(Error::message("error.audio_empty"));
        }

        let settings = self.assistant.config.audio_settings();
        let key = match self.load_fish_key().await {
            Ok(key) => key,
            Err(err) => {
                clear_transcribe(self);
                self.reset_idle(handle, Some(err.0.clone()));
                return Err(err);
            }
        };

        let transcribe_res = tokio::select! {
            _ = cancel.cancelled() => {
                clear_transcribe(self);
                return Ok(DictationResult {
                    text: String::new(),
                    auto_send: false,
                    cancelled: true,
                });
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

        clear_transcribe(self);
        if cancel.is_cancelled() {
            return Ok(DictationResult {
                text: String::new(),
                auto_send: false,
                cancelled: true,
            });
        }

        match transcribe_res {
            Ok(text) => {
                self.reset_idle(handle, None);
                if text.trim().is_empty() {
                    return Err(Error::message("error.audio_empty"));
                }
                Ok(DictationResult {
                    text,
                    auto_send: settings.auto_send_dictation,
                    cancelled: false,
                })
            }
            Err(err) => {
                self.reset_idle(handle, Some(err.0.clone()));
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
        crate::sync_tray_menu(&handle);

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
        crate::sync_tray_menu(&handle);
        let _ = handle.emit_to("main", "voice-event", VoiceEvent::DictationCancelled { reason });
    }

    pub async fn start_voice_call(
        self: &Arc<Self>,
        handle: &AppHandle,
        profile_id: String,
        on_level: Channel<Response>,
    ) -> Result<VoiceSnapshot> {
        self.stop_mic_test();
        self.stop_speech(handle);
        if self.state.lock().unwrap().call.is_some()
            || self.state.lock().unwrap().dictation.is_some()
            || self.state.lock().unwrap().dictation_transcribe.is_some()
        {
            return Err(Error::message("error.voice_busy"));
        }
        // Validate both chat profile and Fish Audio API key upfront
        let _ = self.assistant.config.profile(&profile_id)?;
        let key = self.load_fish_key().await?;
        let settings = self.assistant.config.audio_settings();

        // Update state -> Connecting
        {
            let mut st = self.state.lock().unwrap();
            st.snapshot = VoiceSnapshot {
                mode: VoiceMode::Call,
                phase: VoicePhase::Connecting,
                model: settings.tts_model,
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

        // Open capture FIRST so Bluetooth headsets switch to HFP before opening output
        let capture = match CaptureStream::open(settings.input_device.as_deref()) {
            Ok(c) => c,
            Err(err) => {
                self.reset_idle(handle, Some(err.0.clone()));
                return Err(err);
            }
        };

        // Shared AEC3 render-reference ring buffer (16 kHz mono i16)
        let render_rb = HeapRb::<i16>::new(CAPTURE_SAMPLE_RATE as usize * 2);
        let (render_prod, render_cons) = render_rb.split();

        let speaker = match SpeakerHandle::spawn(
            settings.output_device.clone(),
            Some(render_prod),
            Some(on_level.clone()),
        ) {
            Ok(s) => Arc::new(s),
            Err(err) => {
                drop(capture);
                self.reset_idle(handle, Some(err.0.clone()));
                return Err(err);
            }
        };

        // Connect Fish Audio Realtime ASR (`transcribe-stream-2`)
        let manual_ptt = settings.voice_input_mode == VoiceInputMode::PushToTalk;
        let asr_ws = match fish::connect_asr_realtime(key.as_str(), manual_ptt).await {
            Ok(ws) => ws,
            Err(err) => {
                drop(capture);
                speaker.shutdown();
                self.reset_idle(handle, Some(err.0.clone()));
                return Err(err);
            }
        };

        let cancel = CancellationToken::new();
        let muted = Arc::new(AtomicBool::new(false));
        let ptt_active = Arc::new(AtomicBool::new(false));
        let input_mode = Arc::new(AtomicU8::new(if manual_ptt { 1 } else { 0 }));
        let (interrupt_tx, interrupt_rx) = mpsc::channel::<()>(16);
        let (ptt_release_tx, ptt_release_rx) = mpsc::channel::<()>(16);

        {
            let mut st = self.state.lock().unwrap();
            st.call = Some(ActiveCall {
                cancel: cancel.clone(),
                muted: muted.clone(),
                ptt_active: ptt_active.clone(),
                input_mode: input_mode.clone(),
                speaker: speaker.clone(),
                interrupt_tx: interrupt_tx.clone(),
            });
            st.snapshot = VoiceSnapshot {
                mode: VoiceMode::Call,
                phase: VoicePhase::Listening,
                model: settings.tts_model,
                input_mode: settings.voice_input_mode,
                dictation_mode: settings.dictation_mode,
                turn_id: None,
                mic_active: true,
                muted: false,
                ptt_active: false,
                status: Some(Message::new("voice.state_listening")),
                error: None,
            };
        }
        self.emit_state(handle);
        crate::sync_tray_menu(handle);

        // Spawn Capture + DSP (`sonora` AEC3 + `earshot` VAD) thread
        let (pcm_tx, pcm_rx) = mpsc::channel::<Vec<u8>>(64);
        let dsp_cancel = cancel.clone();
        let dsp_muted = muted.clone();
        let dsp_ptt = ptt_active.clone();
        let dsp_mode = input_mode.clone();
        let dsp_speaker = speaker.clone();
        let dsp_interrupt = interrupt_tx.clone();
        let dsp_ptt_release = ptt_release_tx.clone();
        let enable_aec = settings.echo_cancellation;
        let enable_barge_in = settings.barge_in;

        std::thread::Builder::new()
            .name("velt-call-dsp".into())
            .spawn(move || {
                run_call_capture_dsp(
                    capture,
                    render_cons,
                    dsp_cancel,
                    dsp_muted,
                    dsp_ptt,
                    dsp_mode,
                    dsp_speaker,
                    dsp_interrupt,
                    dsp_ptt_release,
                    pcm_tx,
                    on_level,
                    enable_aec,
                    enable_barge_in,
                );
            })
            .map_err(|_| Error::message("error.audio_device"))?;

        // Spawn Async Call Orchestrator
        let service = self.clone();
        let app_handle = handle.clone();
        let key_str = key.as_str().to_owned();
        tokio::spawn(async move {
            service
                .run_call_orchestrator(
                    app_handle,
                    profile_id,
                    key_str,
                    settings,
                    asr_ws,
                    pcm_rx,
                    interrupt_rx,
                    ptt_release_rx,
                    speaker,
                    cancel,
                )
                .await;
        });

        Ok(self.snapshot())
    }

    pub fn stop_voice_call(&self, handle: &AppHandle) -> VoiceSnapshot {
        let mut had_call = false;
        {
            let mut st = self.state.lock().unwrap();
            if let Some(call) = st.call.take() {
                call.cancel.cancel();
                call.speaker.interrupt();
                call.speaker.shutdown();
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.mic_active = false;
                st.snapshot.muted = false;
                st.snapshot.ptt_active = false;
                st.snapshot.turn_id = None;
                st.snapshot.status = None;
                st.snapshot.error = None;
                had_call = true;
            }
        }
        if had_call {
            self.assistant.stop();
            self.emit_state(handle);
            crate::sync_tray_menu(handle);
        }
        self.snapshot()
    }

    pub fn set_voice_mute(&self, handle: &AppHandle, muted: bool) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            if let Some(call) = &st.call {
                call.muted.store(muted, Ordering::Release);
                st.snapshot.muted = muted;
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

    pub fn set_call_input_mode(&self, handle: &AppHandle, mode: VoiceInputMode) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            if let Some(call) = &st.call {
                call.input_mode.store(
                    if mode == VoiceInputMode::PushToTalk { 1 } else { 0 },
                    Ordering::Release,
                );
                call.ptt_active.store(false, Ordering::Release);
                st.snapshot.input_mode = mode;
                st.snapshot.ptt_active = false;
                changed = true;
            }
        }
        if changed {
            self.emit_state(handle);
        }
        self.snapshot()
    }

    pub fn voice_ptt_press(&self, handle: &AppHandle) -> VoiceSnapshot {
        let mut changed = false;
        {
            let mut st = self.state.lock().unwrap();
            let should_update = if let Some(call) = &st.call {
                call.ptt_active.store(true, Ordering::Release);
                if call.speaker.is_playing()
                    || matches!(st.snapshot.phase, VoicePhase::Speaking | VoicePhase::Thinking)
                {
                    let _ = call.interrupt_tx.try_send(());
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

    pub fn voice_ptt_release(&self, handle: &AppHandle) -> VoiceSnapshot {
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

    pub fn interrupt_voice(&self, handle: &AppHandle) -> VoiceSnapshot {
        let maybe_tx = {
            let st = self.state.lock().unwrap();
            st.call.as_ref().map(|c| c.interrupt_tx.clone())
        };
        if let Some(tx) = maybe_tx {
            let _ = tx.try_send(());
        } else {
            self.stop_speech(handle);
        }
        self.snapshot()
    }

    /// Privacy invariant (`ISS-16`): tear down microphone when Velt panel hides (by default).
    pub fn on_panel_hidden(&self, handle: &AppHandle) {
        self.stop_mic_test();
        let stop_mic = self.assistant.config.audio_settings().stop_mic_on_hide;
        if !stop_mic {
            return;
        }
        let (active_dict, active_transcribe) = {
            let mut st = self.state.lock().unwrap();
            let active = st.dictation.take();
            let transcribe = st.dictation_transcribe.take().map(|(_, tok)| tok);
            if active.is_some() || transcribe.is_some() {
                st.snapshot.mic_active = false;
                st.snapshot.ptt_active = false;
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.status = None;
            }
            (active, transcribe)
        };
        let had_dictation = active_dict.is_some() || active_transcribe.is_some();
        if let Some(tok) = active_transcribe {
            tok.cancel();
        }
        if let Some(active) = active_dict {
            active.cancel.cancel();
            active.stop_after_frames.store(0, Ordering::Release);
        }
        if had_dictation {
            self.emit_state(handle);
            crate::sync_tray_menu(handle);
        }
        if self.state.lock().unwrap().call.is_some() {
            self.stop_voice_call(handle);
        }
    }

    pub fn on_new_chat(&self, handle: &AppHandle) {
        self.stop_speech(handle);
        if self.state.lock().unwrap().call.is_some() {
            self.stop_voice_call(handle);
        }
    }

    pub fn shutdown(&self, handle: &AppHandle) {
        self.stop_mic_test();
        self.stop_speech(handle);
        self.stop_voice_call(handle);
        let (active, transcribe) = {
            let mut st = self.state.lock().unwrap();
            let active = st.dictation.take();
            let transcribe = st.dictation_transcribe.take().map(|(_, tok)| tok);
            if active.is_some() || transcribe.is_some() {
                st.snapshot.mic_active = false;
                st.snapshot.ptt_active = false;
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.status = None;
                st.snapshot.error = None;
            }
            (active, transcribe)
        };
        let had_dictation = active.is_some() || transcribe.is_some();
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

    #[allow(clippy::too_many_arguments)]
    async fn run_call_orchestrator(
        self: Arc<Self>,
        handle: AppHandle,
        profile_id: String,
        key: String,
        settings: AudioSettings,
        asr_ws: fish::FishWsStream,
        mut pcm_rx: mpsc::Receiver<Vec<u8>>,
        mut interrupt_rx: mpsc::Receiver<()>,
        mut ptt_release_rx: mpsc::Receiver<()>,
        speaker: Arc<SpeakerHandle>,
        cancel: CancellationToken,
    ) {
        let (mut asr_sink, mut asr_stream) = asr_ws.split();
        let (asr_ctrl_tx, mut asr_ctrl_rx) = mpsc::channel::<Vec<u8>>(32);

        // Task 1: Forward PCM chunks, finalize signals, agent_speaking flags & keepalives to Fish ASR WS
        let send_cancel = cancel.clone();
        let asr_writer = tokio::spawn(async move {
            let mut keepalive = tokio::time::interval(Duration::from_secs(15));
            keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = send_cancel.cancelled() => {
                        if let Ok(done) = fish::encode_asr_control("audio_done") {
                            let _ = asr_sink.send(WsMsg::Binary(done.into())).await;
                        }
                        break;
                    }
                    Some(pcm_chunk) = pcm_rx.recv() => {
                        if let Ok(frame) = fish::encode_asr_audio(&pcm_chunk)
                            && asr_sink.send(WsMsg::Binary(frame.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Some(_) = ptt_release_rx.recv() => {
                        if let Ok(frame) = fish::encode_asr_control("finalize")
                            && asr_sink.send(WsMsg::Binary(frame.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Some(ctrl_frame) = asr_ctrl_rx.recv() => {
                        if asr_sink.send(WsMsg::Binary(ctrl_frame.into())).await.is_err() {
                            break;
                        }
                    }
                    _ = keepalive.tick() => {
                        if let Ok(ka) = fish::encode_asr_control("keepalive")
                            && asr_sink.send(WsMsg::Binary(ka.into())).await.is_err()
                        {
                            break;
                        }
                    }
                }
            }
        });

        let mut lifecycle_rx = self.assistant.subscribe_lifecycle();
        let mut active_turn_id: Option<String> = None;
        let mut active_tts_tx: Option<mpsc::Sender<TtsFeed>> = None;
        let mut active_tts_cancel: Option<CancellationToken> = None;
        let mut streamed_any_delta = false;
        let mut speech_filter =
            filter::StreamSpeechFilter::new(self.assistant.config.language(), settings.expressive_cues);

        let session_start = Instant::now();
        let mut last_activity = Instant::now();
        let mut idle_tick = tokio::time::interval(Duration::from_secs(5));
        let mut exit_error: Option<Message> = None;

        let cancel_tts = |tts_tx: &mut Option<mpsc::Sender<TtsFeed>>,
                          tts_cancel: &mut Option<CancellationToken>,
                          spk: &Arc<SpeakerHandle>,
                          asr_ctrl: &mpsc::Sender<Vec<u8>>| {
            if let Some(tok) = tts_cancel.take() {
                tok.cancel();
            }
            tts_tx.take();
            spk.interrupt();
            if let Ok(frame) = fish::encode_asr_agent_speaking(false) {
                let _ = asr_ctrl.try_send(frame);
            }
        };

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,

                _ = idle_tick.tick() => {
                    if session_start.elapsed() >= VOICE_MAX_SESSION {
                        exit_error = Some(Message::new("error.audio_session_limit"));
                        break;
                    }
                    if active_turn_id.is_none()
                        && !speaker.is_playing()
                        && last_activity.elapsed() >= VOICE_IDLE_TIMEOUT
                    {
                        exit_error = Some(Message::new("error.audio_idle_timeout"));
                        break;
                    }
                }

                Some(_) = interrupt_rx.recv() => {
                    last_activity = Instant::now();
                    cancel_tts(&mut active_tts_tx, &mut active_tts_cancel, &speaker, &asr_ctrl_tx);
                    if active_turn_id.take().is_some() {
                        self.assistant.stop();
                    }
                    self.update_state(&handle, |snap| {
                        if snap.mode == VoiceMode::Call {
                            snap.phase = if snap.muted { VoicePhase::Muted } else { VoicePhase::Listening };
                            snap.status = Some(Message::new(if snap.muted {
                                "voice.state_muted"
                            } else {
                                "voice.state_listening"
                            }));
                        }
                    });
                }

                frame = asr_stream.next() => {
                    let Some(frame) = frame else {
                        if !cancel.is_cancelled() {
                            exit_error = Some(Message::new("error.stream_interrupted"));
                        }
                        break;
                    };
                    let Ok(WsMsg::Binary(bin)) = frame else { continue };
                    let Ok(ev) = fish::decode_asr_server_frame(&bin) else { continue };
                    match ev {
                        fish::AsrRealtimeEvent::SpeechStart => {
                            last_activity = Instant::now();
                        }
                        fish::AsrRealtimeEvent::UserTurnTaken => {
                            last_activity = Instant::now();
                            if settings.barge_in && (speaker.is_playing() || active_turn_id.is_some()) {
                                cancel_tts(&mut active_tts_tx, &mut active_tts_cancel, &speaker, &asr_ctrl_tx);
                                if active_turn_id.take().is_some() {
                                    self.assistant.stop();
                                }
                            }
                        }
                        fish::AsrRealtimeEvent::Draft { text } => {
                            last_activity = Instant::now();
                            if !text.is_empty() {
                                let _ = handle.emit_to("main", "voice-event", VoiceEvent::LiveCaption {
                                    text,
                                    is_final: false,
                                });
                            }
                        }
                        fish::AsrRealtimeEvent::Committed { text, user_turn } => {
                            last_activity = Instant::now();
                            if !user_turn || text.trim().is_empty() {
                                continue;
                            }
                            let _ = handle.emit_to("main", "voice-event", VoiceEvent::LiveCaption {
                                text: text.clone(),
                                is_final: true,
                            });
                            // Cancel any prior speech/turn before launching new spoken turn
                            cancel_tts(&mut active_tts_tx, &mut active_tts_cancel, &speaker, &asr_ctrl_tx);
                            if active_turn_id.take().is_some() {
                                self.assistant.stop();
                            }
                            self.update_state(&handle, |snap| {
                                snap.phase = VoicePhase::Thinking;
                                snap.status = Some(Message::new("voice.state_thinking"));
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
                                        settings.expressive_cues,
                                    );
                                }
                                Err(err) => {
                                    self.update_state(&handle, |snap| {
                                        snap.phase = if snap.muted { VoicePhase::Muted } else { VoicePhase::Listening };
                                        snap.error = Some(err.0.clone());
                                    });
                                }
                            }
                        }
                        fish::AsrRealtimeEvent::Error { recoverable, .. } => {
                            if !recoverable {
                                exit_error = Some(Message::new("error.provider_stream"));
                                break;
                            }
                        }
                        fish::AsrRealtimeEvent::SessionDone => break,
                        _ => {}
                    }
                }

                Ok(ev) = lifecycle_rx.recv() => {
                    match ev {
                        TurnLifecycle::Delta { id, text } if active_turn_id.as_deref() == Some(id.as_str()) => {
                            last_activity = Instant::now();
                            let pieces = speech_filter.push_delta(&text);
                            for (piece, flush) in pieces {
                                streamed_any_delta = true;
                                if active_tts_tx.is_none() {
                                    let (tx, tok) = spawn_live_tts_task(
                                        self.clone(),
                                        handle.clone(),
                                        key.clone(),
                                        settings.clone(),
                                        speaker.clone(),
                                        asr_ctrl_tx.clone(),
                                        cancel.child_token(),
                                    );
                                    active_tts_tx = Some(tx);
                                    active_tts_cancel = Some(tok);
                                }
                                if let Some(tx) = &active_tts_tx {
                                    let _ = tx.send(TtsFeed::Text { text: piece, flush }).await;
                                }
                            }
                        }
                        TurnLifecycle::ToolStarted { id } if active_turn_id.as_deref() == Some(id.as_str()) => {
                            self.update_state(&handle, |snap| {
                                snap.phase = VoicePhase::ToolRunning;
                                snap.status = Some(Message::new("voice.state_tool"));
                            });
                        }
                        TurnLifecycle::AnswerReset { id } if active_turn_id.as_deref() == Some(id.as_str()) => {
                            // ISS-14: Discard preamble speech cleanly before post-tool answer streams
                            cancel_tts(&mut active_tts_tx, &mut active_tts_cancel, &speaker, &asr_ctrl_tx);
                            streamed_any_delta = false;
                            speech_filter = filter::StreamSpeechFilter::new(
                                self.assistant.config.language(),
                                settings.expressive_cues,
                            );
                        }
                        TurnLifecycle::Complete { id, answer } if active_turn_id.as_deref() == Some(id.as_str()) => {
                            last_activity = Instant::now();
                            active_turn_id = None;
                            let tail = if streamed_any_delta {
                                speech_filter.finish()
                            } else {
                                // ISS-15: Non-streaming profile or OpenRouter retry delivered answer only in finish()
                                let prepared = filter::prepare_read_aloud(
                                    &answer,
                                    self.assistant.config.language(),
                                    settings.expressive_cues,
                                );
                                if prepared.is_empty() { vec![] } else { vec![(prepared, true)] }
                            };
                            if !tail.is_empty() && active_tts_tx.is_none() {
                                let (tx, tok) = spawn_live_tts_task(
                                    self.clone(),
                                    handle.clone(),
                                    key.clone(),
                                    settings.clone(),
                                    speaker.clone(),
                                    asr_ctrl_tx.clone(),
                                    cancel.child_token(),
                                );
                                active_tts_tx = Some(tx);
                                active_tts_cancel = Some(tok);
                            }
                            if let Some(tx) = active_tts_tx.take() {
                                for (piece, flush) in tail {
                                    let _ = tx.send(TtsFeed::Text { text: piece, flush }).await;
                                }
                                let _ = tx.send(TtsFeed::Finish).await;
                            } else {
                                self.update_state(&handle, |snap| {
                                    if snap.mode == VoiceMode::Call {
                                        snap.phase = if snap.muted { VoicePhase::Muted } else { VoicePhase::Listening };
                                        snap.status = Some(Message::new("voice.state_listening"));
                                    }
                                });
                            }
                        }
                        TurnLifecycle::Stopped { id } if active_turn_id.as_deref() == Some(id.as_str()) => {
                            active_turn_id = None;
                            cancel_tts(&mut active_tts_tx, &mut active_tts_cancel, &speaker, &asr_ctrl_tx);
                        }
                        TurnLifecycle::Failed { id, status } if active_turn_id.as_deref() == Some(id.as_str()) => {
                            active_turn_id = None;
                            cancel_tts(&mut active_tts_tx, &mut active_tts_cancel, &speaker, &asr_ctrl_tx);
                            self.update_state(&handle, |snap| {
                                if snap.mode == VoiceMode::Call {
                                    snap.phase = if snap.muted { VoicePhase::Muted } else { VoicePhase::Listening };
                                    snap.error = Some(status.clone());
                                }
                            });
                        }
                        _ => {}
                    }
                }
            }
        }

        // Clean unconditional teardown
        cancel.cancel();
        cancel_tts(&mut active_tts_tx, &mut active_tts_cancel, &speaker, &asr_ctrl_tx);
        let _ = asr_writer.await;
        speaker.shutdown();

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
                    model: settings.tts_model,
                    input_mode: settings.voice_input_mode,
                    dictation_mode: settings.dictation_mode,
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
            crate::sync_tray_menu(&handle);
        }
    }

    fn reset_idle(&self, handle: &AppHandle, error: Option<Message>) {
        {
            let mut st = self.state.lock().unwrap();
            st.snapshot.mode = VoiceMode::Idle;
            st.snapshot.phase = if error.is_some() {
                VoicePhase::Error
            } else {
                VoicePhase::Idle
            };
            st.snapshot.mic_active = false;
            st.snapshot.muted = false;
            st.snapshot.ptt_active = false;
            st.snapshot.turn_id = None;
            st.snapshot.status = None;
            st.snapshot.error = error;
        }
        self.emit_state(handle);
    }

    fn update_state(&self, handle: &AppHandle, change: impl FnOnce(&mut VoiceSnapshot)) {
        {
            let mut st = self.state.lock().unwrap();
            change(&mut st.snapshot);
        }
        self.emit_state(handle);
    }

    fn emit_state(&self, handle: &AppHandle) {
        let snapshot = self.snapshot();
        let _ = handle.emit_to("main", "voice-event", VoiceEvent::State { snapshot });
    }
}

enum TtsFeed {
    Text { text: String, flush: bool },
    Finish,
}

fn spawn_live_tts_task(
    service: Arc<AudioService>,
    handle: AppHandle,
    key: String,
    settings: AudioSettings,
    speaker: Arc<SpeakerHandle>,
    asr_ctrl_tx: mpsc::Sender<Vec<u8>>,
    cancel: CancellationToken,
) -> (mpsc::Sender<TtsFeed>, CancellationToken) {
    let (tx, mut rx) = mpsc::channel::<TtsFeed>(64);
    let tok = cancel.clone();
    let epoch = speaker.current_epoch();
    tokio::spawn(async move {
        let ws = match fish::connect_tts_live(&key, &settings).await {
            Ok(ws) => ws,
            Err(err) => {
                service.update_state(&handle, |snap| {
                    if snap.mode == VoiceMode::Call {
                        snap.error = Some(err.0.clone());
                    }
                });
                return;
            }
        };
        let (mut sink, mut stream) = ws.split();
        let writer_cancel = cancel.clone();
        let writer = tokio::spawn(async move {
            while let Some(item) = tokio::select! {
                _ = writer_cancel.cancelled() => None,
                msg = rx.recv() => msg,
            } {
                match item {
                    TtsFeed::Text { text, flush } => {
                        if let Ok(frame) = fish::encode_tts_text(&text)
                            && sink.send(WsMsg::Binary(frame.into())).await.is_err()
                        {
                            break;
                        }
                        if flush
                            && let Ok(f) = fish::encode_tts_control("flush")
                            && sink.send(WsMsg::Binary(f.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    TtsFeed::Finish => {
                        if let Ok(stop) = fish::encode_tts_control("stop") {
                            let _ = sink.send(WsMsg::Binary(stop.into())).await;
                        }
                        break;
                    }
                }
            }
            if writer_cancel.is_cancelled()
                && let Ok(stop) = fish::encode_tts_control("stop")
            {
                let _ = sink.send(WsMsg::Binary(stop.into())).await;
            }
        });

        let mut carry = None;
        let mut pcm = Vec::with_capacity(4096);
        let mut speaking_announced = false;

        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => None,
                msg = stream.next() => msg,
            };
            let Some(Ok(frame)) = next else { break };
            let WsMsg::Binary(bin) = frame else { continue };
            match fish::decode_tts_server_frame(&bin) {
                Ok(fish::TtsLiveFrame::Audio(bytes)) if !bytes.is_empty() => {
                    pcm.clear();
                    fish::decode_pcm16_bytes(&bytes, &mut carry, &mut pcm);
                    if !pcm.is_empty() {
                        if !speaking_announced {
                            speaking_announced = true;
                            if let Ok(msg) = fish::encode_asr_agent_speaking(true) {
                                let _ = asr_ctrl_tx.try_send(msg);
                            }
                            service.update_state(&handle, |snap| {
                                if snap.mode == VoiceMode::Call {
                                    snap.phase = VoicePhase::Speaking;
                                    snap.status = Some(Message::new("voice.state_speaking"));
                                }
                            });
                        }
                        if !speaker.push(epoch, pcm.clone()) {
                            break;
                        }
                    }
                }
                Ok(fish::TtsLiveFrame::Finished) => break,
                Ok(fish::TtsLiveFrame::Error(_)) => break,
                _ => {}
            }
        }

        let _ = writer.await;
        if !cancel.is_cancelled() && speaking_announced {
            speaker.drain(epoch).await;
            if let Ok(msg) = fish::encode_asr_agent_speaking(false) {
                let _ = asr_ctrl_tx.try_send(msg);
            }
            service.update_state(&handle, |snap| {
                if snap.mode == VoiceMode::Call && snap.phase == VoicePhase::Speaking {
                    snap.phase = if snap.muted {
                        VoicePhase::Muted
                    } else {
                        VoicePhase::Listening
                    };
                    snap.status = Some(Message::new(if snap.muted {
                        "voice.state_muted"
                    } else {
                        "voice.state_listening"
                    }));
                }
            });
        }
    });
    (tx, tok)
}

#[allow(clippy::too_many_arguments)]
fn run_call_capture_dsp(
    mut capture: CaptureStream,
    mut render_cons: ringbuf::HeapCons<i16>,
    cancel: CancellationToken,
    muted: Arc<AtomicBool>,
    ptt_active: Arc<AtomicBool>,
    input_mode: Arc<AtomicU8>,
    speaker: Arc<SpeakerHandle>,
    interrupt_tx: mpsc::Sender<()>,
    ptt_release_tx: mpsc::Sender<()>,
    pcm_tx: mpsc::Sender<Vec<u8>>,
    on_level: Channel<Response>,
    enable_aec: bool,
    enable_barge_in: bool,
) {
    let mut apm = if enable_aec {
        let cfg = ApmConfig {
            echo_canceller: Some(EchoCanceller::default()),
            noise_suppression: Some(NoiseSuppression::default()),
            gain_controller2: Some(GainController2::default()),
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
    let mut raw_frame = [0i16; CAPTURE_FRAME];
    let mut apm_in_queue = Vec::<i16>::with_capacity(512);
    let mut apm_out_queue = Vec::<i16>::with_capacity(512);
    let mut render_block = [0i16; APM_FRAME];
    let mut render_out = [0i16; APM_FRAME];
    let mut cap_out = [0i16; APM_FRAME];
    let mut vad_frame = [0i16; CAPTURE_FRAME];

    let mut pre_roll = std::collections::VecDeque::<i16>::with_capacity(PRE_ROLL_SAMPLES + 512);
    let mut send_buf = Vec::<u8>::with_capacity(2048);
    let mut speech_hangover_frames: u32 = 0; // ~1.8s = 112 * 16ms frames
    let mut barge_in_frames: u32 = 0;
    let mut ptt_was_active = false;
    let mut ptt_post_roll_frames: u32 = 0;
    let mut last_meter = Instant::now();

    while !cancel.is_cancelled() {
        if capture.read(&mut raw_frame).is_err() {
            break;
        }
        let is_muted = muted.load(Ordering::Acquire);
        if is_muted {
            barge_in_frames = 0;
            speaker.set_ducked(false);
            if last_meter.elapsed() >= Duration::from_millis(66) {
                last_meter = Instant::now();
                let _ = on_level.send(Response::new(silence_meter_frame().to_vec()));
            }
            continue;
        }

        // Run Sonora WebRTC APM (AEC3 + NS + AGC2 + HPF) in 10 ms (160-sample) chunks
        if let Some(ref mut proc) = apm {
            apm_in_queue.extend_from_slice(&raw_frame);
            while apm_in_queue.len() >= APM_FRAME {
                // Feed any available render reference frame first
                render_block.fill(0);
                let n = render_cons.pop_slice(&mut render_block);
                if n > 0 {
                    let _ = proc.process_render_i16(&render_block, &mut render_out);
                }
                let src: Vec<i16> = apm_in_queue.drain(..APM_FRAME).collect();
                if proc.process_capture_i16(&src, &mut cap_out).is_ok() {
                    apm_out_queue.extend_from_slice(&cap_out);
                } else {
                    apm_out_queue.extend_from_slice(&src);
                }
            }
        } else {
            // Drain unused render samples so ringbuf stays clear
            while render_cons.try_pop().is_some() {}
            apm_out_queue.extend_from_slice(&raw_frame);
        }

        while apm_out_queue.len() >= CAPTURE_FRAME {
            for (dst, val) in vad_frame.iter_mut().zip(apm_out_queue.drain(..CAPTURE_FRAME)) {
                *dst = val;
            }
            let score = vad.predict(vad_frame);
            let is_voice = score.is_voice();
            let strong_voice = score.as_f32() >= 0.72;
            let ptt_mode = input_mode.load(Ordering::Acquire) == 1;
            let speaking = speaker.is_playing();

            // Backchannel-tolerant barge-in during assistant playback
            if speaking && enable_barge_in && !ptt_mode {
                if strong_voice {
                    barge_in_frames = barge_in_frames.saturating_add(1);
                    if barge_in_frames >= 6 {
                        // ~96ms grace window: gentle -8 dB ducking
                        speaker.set_ducked(true);
                    }
                    if barge_in_frames >= 16 {
                        // ~256ms sustained speech -> hard barge-in!
                        speaker.set_ducked(false);
                        barge_in_frames = 0;
                        let _ = interrupt_tx.try_send(());
                    }
                } else {
                    if barge_in_frames > 0 {
                        barge_in_frames = 0;
                        speaker.set_ducked(false);
                    }
                }
            } else {
                if barge_in_frames > 0 {
                    barge_in_frames = 0;
                    speaker.set_ducked(false);
                }
            }

            // Decide whether to stream audio up to Fish `transcribe-stream-2`
            let mut finalize_ptt_now = false;
            let should_send = if ptt_mode {
                let held = ptt_active.load(Ordering::Acquire);
                if held {
                    ptt_was_active = true;
                    ptt_post_roll_frames = 0;
                    true
                } else if ptt_was_active {
                    ptt_was_active = false;
                    ptt_post_roll_frames = CALL_PTT_POST_ROLL_FRAMES;
                    true
                } else if ptt_post_roll_frames > 0 {
                    ptt_post_roll_frames -= 1;
                    if ptt_post_roll_frames == 0 {
                        finalize_ptt_now = true;
                    }
                    true
                } else {
                    false
                }
            } else {
                ptt_was_active = false;
                ptt_post_roll_frames = 0;
                if is_voice {
                    if speech_hangover_frames == 0 && !pre_roll.is_empty() {
                        // Flush 300ms pre-roll so opening syllable isn't clipped!
                        for s in pre_roll.drain(..) {
                            send_buf.extend_from_slice(&s.to_le_bytes());
                        }
                    }
                    speech_hangover_frames = 115; // ~1.84s hangover so Fish EOT sees trailing silence
                } else if speech_hangover_frames > 0 {
                    speech_hangover_frames -= 1;
                } else {
                    for &s in &vad_frame {
                        if pre_roll.len() >= PRE_ROLL_SAMPLES {
                            pre_roll.pop_front();
                        }
                        pre_roll.push_back(s);
                    }
                }
                speech_hangover_frames > 0
            };

            if should_send {
                for &s in &vad_frame {
                    send_buf.extend_from_slice(&s.to_le_bytes());
                }
                // Send in 40 ms (1280 byte) Fish ASR frames
                while send_buf.len() >= 1280 {
                    let chunk: Vec<u8> = send_buf.drain(..1280).collect();
                    if pcm_tx.try_send(chunk).is_err() {
                        break;
                    }
                }
                if finalize_ptt_now {
                    if !send_buf.is_empty() {
                        let tail = std::mem::take(&mut send_buf);
                        let _ = pcm_tx.try_send(tail);
                    }
                    let _ = ptt_release_tx.try_send(());
                }
            } else if !send_buf.is_empty() {
                let tail = std::mem::take(&mut send_buf);
                let _ = pcm_tx.try_send(tail);
            }

            if !speaking && last_meter.elapsed() >= Duration::from_millis(33) {
                last_meter = Instant::now();
                let meter = compute_meter_frame(1, is_voice, &vad_frame);
                let _ = on_level.send(Response::new(meter.to_vec()));
            }
        }
    }
    speaker.set_ducked(false);
}

fn push_downsampled_24k_to_16k(pcm_24k: &[i16], prod: &mut ringbuf::HeapProd<i16>) {
    if pcm_24k.len() < 2 {
        return;
    }
    // Exact 3:2 linear downsample (24 kHz -> 16 kHz)
    let out_len = (pcm_24k.len() * 2) / 3;
    for i in 0..out_len {
        let pos = i as f32 * 1.5;
        let idx = (pos as usize).min(pcm_24k.len().saturating_sub(2));
        let frac = pos - idx as f32;
        let a = pcm_24k[idx] as f32;
        let b = pcm_24k[idx + 1] as f32;
        let sample = (a + (b - a) * frac).round() as i16;
        let _ = prod.try_push(sample);
    }
}

fn silence_meter_frame() -> [u8; 12] {
    [0u8; 12]
}

fn compute_meter_frame(source: u8, vad_active: bool, samples: &[i16]) -> [u8; 12] {
    let mut frame = [0u8; 12];
    frame[0] = source;
    frame[1] = u8::from(vad_active);
    if samples.is_empty() {
        return frame;
    }
    let mut sum_sq = 0.0f64;
    let mut peak = 0i32;
    for &s in samples {
        let v = s as i32;
        peak = peak.max(v.abs());
        sum_sq += (v as f64) * (v as f64);
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() / 32768.0;
    let peak_norm = peak as f64 / 32768.0;
    // Perceptual compression so normal voice fills 25%..90% nicely
    frame[2] = ((rms.sqrt() * 2.2).clamp(0.0, 1.0) * 255.0).round() as u8;
    frame[3] = ((peak_norm.sqrt() * 1.8).clamp(0.0, 1.0) * 255.0).round() as u8;

    // 8 temporal sub-bands for crisp animated bar visualization
    let step = (samples.len() / 8).max(1);
    for b in 0..8 {
        let start = b * step;
        let end = ((b + 1) * step).min(samples.len());
        if start >= end {
            break;
        }
        let mut band_sq = 0.0f64;
        for &s in &samples[start..end] {
            band_sq += (s as f64) * (s as f64);
        }
        let b_rms = (band_sq / (end - start) as f64).sqrt() / 32768.0;
        frame[4 + b] = ((b_rms.sqrt() * 2.3).clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsample_24k_to_16k_preserves_exact_ratio_and_handles_tiny_inputs() {
        let rb = HeapRb::<i16>::new(1024);
        let (mut prod, mut cons) = rb.split();
        push_downsampled_24k_to_16k(&[], &mut prod);
        push_downsampled_24k_to_16k(&[100], &mut prod);
        assert!(cons.try_pop().is_none());

        let input = vec![1200i16; 480];
        push_downsampled_24k_to_16k(&input, &mut prod);
        let mut out = vec![0i16; 512];
        let n = cons.pop_slice(&mut out);
        assert_eq!(n, 320);
        assert!(out[..n].iter().all(|&s| s == 1200));
    }

    #[test]
    fn meter_frame_encodes_12_byte_wire_protocol() {
        let silent = compute_meter_frame(1, false, &[0i16; 256]);
        assert_eq!(silent[0], 1);
        assert_eq!(silent[1], 0);
        assert_eq!(silent[2], 0);
        assert_eq!(silent[3], 0);

        let loud: Vec<i16> = (0..256)
            .map(|i| ((i as f32 * 0.25).sin() * 14_000.0) as i16)
            .collect();
        let active = compute_meter_frame(2, true, &loud);
        assert_eq!(active[0], 2);
        assert_eq!(active[1], 1);
        assert!(active[2] > 100);
        assert!(active[3] > 100);
        assert!(active[4..12].iter().all(|&b| b > 80));
    }

    #[test]
    fn sonora_apm_and_earshot_vad_process_real_frames() {
        let cfg = ApmConfig {
            echo_canceller: Some(EchoCanceller::default()),
            noise_suppression: Some(NoiseSuppression::default()),
            gain_controller2: Some(GainController2::default()),
            high_pass_filter: Some(HighPassFilter::default()),
            ..Default::default()
        };
        let mut apm = AudioProcessing::builder()
            .config(cfg)
            .capture_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
            .render_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
            .build();

        let render = [500i16; APM_FRAME];
        let mut render_out = [0i16; APM_FRAME];
        apm.process_render_i16(&render, &mut render_out).unwrap();

        let capture = [250i16; APM_FRAME];
        let mut capture_out = [0i16; APM_FRAME];
        apm.process_capture_i16(&capture, &mut capture_out).unwrap();

        let mut vad = earshot::Detector::default_boxed();
        let silence_score = vad.predict([0i16; CAPTURE_FRAME]);
        assert!(!silence_score.is_voice());
    }

    #[test]
    fn earcon_synthesis_is_click_free_and_bounded() {
        for kind in [EarconKind::Start, EarconKind::Stop, EarconKind::Cancel] {
            let pcm = synthesize_earcon(kind);
            assert!(pcm.len() >= 1000 && pcm.len() <= 2000);
            // Raised-cosine envelope starts and ends at exact zero (zero pops/clicks)
            assert_eq!(pcm[0], 0);
            assert_eq!(*pcm.last().unwrap(), 0);
            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            assert!(peak > 500 && peak < 4000, "unexpected peak {peak} for {kind:?}");
        }
    }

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
                    eprintln!("  IN : {} ({}) [default={}]", dev.name, dev.id, dev.is_default);
                }
                for dev in &devices.outputs {
                    assert!(!dev.id.is_empty());
                    eprintln!("  OUT: {} ({}) [default={}]", dev.name, dev.id, dev.is_default);
                }
            }
            Err(err) => {
                // Acceptable on headless CI without PulseAudio/PipeWire running.
                eprintln!("Audio daemon unavailable in test environment: {:?}", err.0.key);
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
        play.write(&[0i16; 480]).expect("PlaybackStream::write failed");
        play.flush();
        play.write(&[0i16; 480]).expect("PlaybackStream::write failed");
        play.drain();
        drop(play);
        eprintln!("[LIVE] CaptureStream + PlaybackStream open/read/write/flush/drain PASSED!");
    }
}
