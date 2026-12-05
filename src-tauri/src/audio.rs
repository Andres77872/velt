use crate::audio_io::{CaptureStream, PlaybackStream, list_devices};
use futures_util::{SinkExt, StreamExt};
use ringbuf::{
    HeapRb,
    traits::{Consumer, Observer, Split},
};
use sonora::{
    AudioProcessing, Config as ApmConfig, StreamConfig as ApmStreamConfig,
    config::{
        AdaptiveDigital, EchoCanceller, FixedDigital, GainController2, HighPassFilter,
        NoiseSuppression,
    },
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Emitter,
    ipc::{Channel, Response},
};
use tokio::sync::{mpsc, oneshot, watch};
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
const RENDER_APM_FRAME: usize = 240; // 10 ms @ 24 kHz (resampled by sonora's PushSincResampler)
const PRE_ROLL_SAMPLES: usize = (CAPTURE_SAMPLE_RATE as usize * 300) / 1000; // 300 ms
const CALL_PTT_POST_ROLL_FRAMES: u32 = 14; // 14 * 16 ms = 224 ms tail on call PTT release
const MAX_RECONNECT_BUFFERED_INPUTS: usize = 16; // ~640 ms @ 40 ms frames
const LIVE_TTS_READ_TIMEOUT_STREAMING: Duration = Duration::from_secs(45);
const LIVE_TTS_READ_TIMEOUT_FINISHING: Duration = Duration::from_secs(20);
const ASR_WS_SEND_TIMEOUT: Duration = Duration::from_secs(5);

fn make_agc2_config() -> GainController2 {
    GainController2 {
        input_volume_controller: false,
        adaptive_digital: Some(AdaptiveDigital {
            headroom_db: 5.0,
            max_gain_db: 30.0,
            initial_gain_db: 6.0,
            max_gain_change_db_per_second: 6.0,
            max_output_noise_level_dbfs: -50.0,
        }),
        fixed_digital: FixedDigital { gain_db: 0.0 },
    }
}

fn set_call_listening(snap: &mut VoiceSnapshot) {
    if snap.mode == VoiceMode::Call {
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
}

fn pack_call_mode(epoch: u64, mode: VoiceInputMode) -> u64 {
    (epoch << 1) | u64::from(mode == VoiceInputMode::PushToTalk)
}

fn unpack_call_mode(raw: u64) -> (u64, VoiceInputMode) {
    let mode = if (raw & 1) == 1 {
        VoiceInputMode::PushToTalk
    } else {
        VoiceInputMode::HandsFree
    };
    (raw >> 1, mode)
}

fn should_block_asr_interrupt(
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

struct NoBargeInGate {
    was_speaking: bool,
    holdoff_frames: u32,
}

impl NoBargeInGate {
    const fn new() -> Self {
        Self {
            was_speaking: false,
            holdoff_frames: 0,
        }
    }

    fn reset(&mut self) {
        self.was_speaking = false;
        self.holdoff_frames = 0;
    }

    fn should_block(
        &mut self,
        enable_barge_in: bool,
        ptt_mode: bool,
        speaking: bool,
        assistant_busy: bool,
        playback_latency_ms: u32,
        capture_latency_ms: u32,
    ) -> bool {
        if speaking {
            self.was_speaking = true;
            self.holdoff_frames = 0;
        } else if self.was_speaking {
            self.was_speaking = false;
            if !enable_barge_in {
                // Cover speaker playout + room reverb (~220 ms) + mic capture latency so
                // acoustic tail cannot re-trigger VAD or form echo loops when AEC is off.
                let tail_ms = playback_latency_ms
                    .saturating_add(capture_latency_ms)
                    .saturating_add(220)
                    .clamp(256, 480);
                self.holdoff_frames = tail_ms.div_ceil(16);
            }
        } else if self.holdoff_frames > 0 {
            self.holdoff_frames -= 1;
        }

        if enable_barge_in || ptt_mode {
            return false;
        }
        speaking || assistant_busy || self.holdoff_frames > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AsrInputMsg {
    Audio { epoch: u64, data: Vec<u8> },
    Finalize { epoch: u64 },
}

impl AsrInputMsg {
    const fn epoch(&self) -> u64 {
        match self {
            Self::Audio { epoch, .. } | Self::Finalize { epoch } => *epoch,
        }
    }
}

enum AsrCtrl {
    AgentSpeaking(bool),
}

enum AsrBridgeEvent {
    Event(fish::AsrRealtimeEvent),
    Fatal(Message),
}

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
    failed: Arc<AtomicBool>,
    render_clear: Arc<AtomicBool>,
    playback_latency_ms: Arc<AtomicU32>,
}

impl SpeakerHandle {
    fn spawn(
        output_device: Option<String>,
        render_tap: Option<ringbuf::HeapProd<i16>>,
        render_clear: Option<Arc<AtomicBool>>,
        level_channel: Option<Channel<Response>>,
    ) -> Result<Self> {
        let mut stream = PlaybackStream::open_with_render_tap(output_device.as_deref(), render_tap)?;
        let initial_latency = stream.latency_ms();
        let (tx, mut rx) = mpsc::unbounded_channel::<SpeakerCmd>();
        let paused = Arc::new(AtomicBool::new(false));
        let ducked = Arc::new(AtomicBool::new(false));
        let epoch = Arc::new(AtomicU64::new(0));
        let active = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let render_clear = render_clear.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let playback_latency_ms = Arc::new(AtomicU32::new(initial_latency));

        let p_paused = paused.clone();
        let p_ducked = ducked.clone();
        let p_epoch = epoch.clone();
        let p_active = active.clone();
        let p_stop = stop.clone();
        let p_failed = failed.clone();
        let p_render_clear = render_clear.clone();
        let p_latency = playback_latency_ms.clone();

        std::thread::Builder::new()
            .name("velt-speaker".into())
            .spawn(move || {
                let mut last_meter = Instant::now();
                let mut last_latency = Instant::now();
                let mut gain = 1.0f32;
                let mut work = Vec::<i16>::with_capacity(2048);
                let mut flushed_epoch = 0u64;
                let mut was_paused = false;

                let do_flush = |stream: &mut PlaybackStream,
                                target_epoch: u64,
                                flushed: &mut u64| {
                    if *flushed < target_epoch {
                        stream.set_paused(false);
                        stream.flush_with_fade();
                        *flushed = target_epoch;
                        p_render_clear.store(true, Ordering::Release);
                        p_active.store(false, Ordering::Release);
                        if let Some(ch) = &level_channel {
                            let _ = ch.send(Response::new(silence_meter_frame().to_vec()));
                        }
                    }
                };

                'speaker: while !p_stop.load(Ordering::Relaxed) {
                    let Some(cmd) = rx.blocking_recv() else {
                        break;
                    };
                    match cmd {
                        SpeakerCmd::Flush(flush_epoch) => {
                            let cur = p_epoch.load(Ordering::Acquire);
                            if flush_epoch == cur {
                                was_paused = false;
                                do_flush(&mut stream, cur, &mut flushed_epoch);
                            }
                        }
                        SpeakerCmd::Drain(drain_epoch, done) => {
                            let aborted = || {
                                drain_epoch != p_epoch.load(Ordering::Acquire)
                                    || p_stop.load(Ordering::Relaxed)
                            };
                            while p_paused.load(Ordering::Acquire) && !aborted() {
                                if !was_paused {
                                    stream.set_paused(true);
                                    was_paused = true;
                                }
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            if was_paused && !p_paused.load(Ordering::Acquire) {
                                stream.set_paused(false);
                                was_paused = false;
                            }
                            if !aborted() {
                                match stream.drain_until(aborted) {
                                    Ok(true) => {
                                        p_active.store(false, Ordering::Release);
                                        if let Some(ch) = &level_channel {
                                            let _ = ch.send(Response::new(
                                                silence_meter_frame().to_vec(),
                                            ));
                                        }
                                    }
                                    Ok(false) => {
                                        was_paused = false;
                                        do_flush(
                                            &mut stream,
                                            p_epoch.load(Ordering::Acquire),
                                            &mut flushed_epoch,
                                        );
                                    }
                                    Err(_) => {
                                        p_failed.store(true, Ordering::Release);
                                        p_active.store(false, Ordering::Release);
                                        if let Some(ch) = &level_channel {
                                            let _ = ch.send(Response::new(
                                                silence_meter_frame().to_vec(),
                                            ));
                                        }
                                        let _ = done.send(());
                                        break 'speaker;
                                    }
                                }
                            }
                            let _ = done.send(());
                        }
                        SpeakerCmd::Chunk(chunk_epoch, pcm) => {
                            if stream.has_failed() {
                                p_failed.store(true, Ordering::Release);
                                p_active.store(false, Ordering::Release);
                                break 'speaker;
                            }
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
                                    if !was_paused {
                                        stream.set_paused(true);
                                        was_paused = true;
                                    }
                                    std::thread::sleep(Duration::from_millis(10));
                                }
                                if was_paused && !p_paused.load(Ordering::Acquire) {
                                    stream.set_paused(false);
                                    was_paused = false;
                                }
                                if chunk_epoch != p_epoch.load(Ordering::Acquire)
                                    || p_stop.load(Ordering::Relaxed)
                                {
                                    was_paused = false;
                                    do_flush(
                                        &mut stream,
                                        p_epoch.load(Ordering::Acquire),
                                        &mut flushed_epoch,
                                    );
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
                                    work.push(
                                        (s as f32 * gain).round().clamp(-32768.0, 32767.0) as i16,
                                    );
                                }
                                let aborted = || {
                                    chunk_epoch != p_epoch.load(Ordering::Acquire)
                                        || p_stop.load(Ordering::Relaxed)
                                };
                                match stream.write_until(&work, aborted) {
                                    Ok(true) => {}
                                    Ok(false) => {
                                        was_paused = false;
                                        do_flush(
                                            &mut stream,
                                            p_epoch.load(Ordering::Acquire),
                                            &mut flushed_epoch,
                                        );
                                        break;
                                    }
                                    Err(_) => {
                                        p_failed.store(true, Ordering::Release);
                                        p_active.store(false, Ordering::Release);
                                        if let Some(ch) = &level_channel {
                                            let _ = ch.send(Response::new(
                                                silence_meter_frame().to_vec(),
                                            ));
                                        }
                                        break 'speaker;
                                    }
                                }
                                if last_latency.elapsed() >= Duration::from_millis(500) {
                                    last_latency = Instant::now();
                                    p_latency.store(stream.latency_ms(), Ordering::Relaxed);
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
            failed,
            render_clear,
            playback_latency_ms,
        })
    }

    fn current_epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    fn push(&self, epoch: u64, pcm: Vec<i16>) -> bool {
        if epoch != self.epoch.load(Ordering::Acquire)
            || self.stop.load(Ordering::Relaxed)
            || self.failed.load(Ordering::Acquire)
        {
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
        self.render_clear.store(true, Ordering::Release);
        let _ = self.tx.send(SpeakerCmd::Flush(next));
    }

    async fn drain(&self, epoch: u64) {
        if self.failed.load(Ordering::Acquire) || self.stop.load(Ordering::Relaxed) {
            return;
        }
        let (tx, rx) = oneshot::channel();
        if self.tx.send(SpeakerCmd::Drain(epoch, tx)).is_ok() {
            let _ = rx.await;
        }
    }

    fn is_playing(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    fn playback_latency_ms(&self) -> u32 {
        self.playback_latency_ms.load(Ordering::Relaxed)
    }

    fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        self.paused.store(false, Ordering::Release);
        self.render_clear.store(true, Ordering::Release);
        let next = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send(SpeakerCmd::Flush(next));
    }
}

struct ThreadDoneGuard(watch::Sender<bool>);

impl Drop for ThreadDoneGuard {
    fn drop(&mut self) {
        let _ = self.0.send(true);
    }
}

struct ActiveDictation {
    id: u64,
    cancel: CancellationToken,
    /// `u32::MAX` = keep recording; `0` = stop immediately; `N` = capture N post-roll frames then stop.
    stop_after_frames: Arc<AtomicU32>,
    samples: Arc<Mutex<Vec<i16>>>,
    done_rx: watch::Receiver<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MicTestCommit {
    Committed,
    Cancelled,
    Busy,
}

struct ActiveMicTest {
    id: u64,
    stop_flag: Arc<AtomicBool>,
}

struct PendingReadAloud {
    id: u64,
    cancel: CancellationToken,
}

struct ActiveReadAloud {
    cancel: CancellationToken,
    speaker: Arc<SpeakerHandle>,
    paused: bool,
}

struct ConnectingCall {
    id: u64,
    cancel: CancellationToken,
}

struct ActiveCall {
    cancel: CancellationToken,
    muted: Arc<AtomicBool>,
    ptt_active: Arc<AtomicBool>,
    mode_state: Arc<AtomicU64>, // packed (epoch << 1) | ptt_bit
    mode_tx: watch::Sender<(u64, VoiceInputMode)>,
    speaker: Arc<SpeakerHandle>,
    interrupt_tx: mpsc::Sender<()>,
}

struct AudioState {
    snapshot: VoiceSnapshot,
    mic_test: Option<ActiveMicTest>,
    mic_test_starting: Option<u64>,
    dictation: Option<ActiveDictation>,
    dictation_starting: Option<(u64, CancellationToken)>,
    dictation_transcribe: Option<(u64, CancellationToken)>,
    read_aloud: Option<ActiveReadAloud>,
    read_aloud_starting: Option<PendingReadAloud>,
    call: Option<ActiveCall>,
    call_connecting: Option<ConnectingCall>,
}

impl AudioState {
    fn has_active_voice_session(&self) -> bool {
        self.call.is_some()
            || self.call_connecting.is_some()
            || self.dictation.is_some()
            || self.dictation_starting.is_some()
            || self.dictation_transcribe.is_some()
    }

    fn is_mic_active(&self) -> bool {
        self.snapshot.mic_active
            || self.call_connecting.is_some()
            || self.dictation_starting.is_some()
            || self.mic_test.is_some()
            || self.mic_test_starting.is_some()
    }

    fn commit_mic_test(&mut self, test_id: u64, stop_flag: Arc<AtomicBool>) -> MicTestCommit {
        if self.mic_test_starting != Some(test_id) {
            return MicTestCommit::Cancelled;
        }
        self.mic_test_starting = None;
        if self.has_active_voice_session() {
            return MicTestCommit::Busy;
        }
        self.mic_test = Some(ActiveMicTest {
            id: test_id,
            stop_flag,
        });
        MicTestCommit::Committed
    }

    fn clear_mic_test(&mut self, test_id: u64) -> bool {
        let matches = self.mic_test.as_ref().is_some_and(|m| m.id == test_id);
        if matches {
            self.mic_test = None;
        }
        matches
    }

    fn commit_dictation(
        &mut self,
        active: ActiveDictation,
        settings: &AudioSettings,
        active_mode: DictationMode,
    ) -> bool {
        let session_id = active.id;
        let valid = self
            .dictation_starting
            .as_ref()
            .is_some_and(|(id, _)| *id == session_id)
            && !active.cancel.is_cancelled();
        if valid {
            self.dictation_starting = None;
            self.dictation = Some(active);
            self.snapshot = VoiceSnapshot {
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
            true
        } else {
            if self
                .dictation_starting
                .as_ref()
                .is_some_and(|(id, _)| *id == session_id)
            {
                self.dictation_starting = None;
            }
            false
        }
    }

    fn fail_dictation(&mut self, session_id: u64, error: Message) -> Option<ActiveDictation> {
        if self.dictation.as_ref().is_none_or(|d| d.id != session_id) {
            return None;
        }
        let active = self.dictation.take();
        self.snapshot.mic_active = false;
        self.snapshot.ptt_active = false;
        self.snapshot.mode = VoiceMode::Idle;
        self.snapshot.phase = VoicePhase::Error;
        self.snapshot.status = None;
        self.snapshot.error = Some(error);
        active
    }

    fn finish_transcribe(&mut self, session_id: u64, error: Option<Message>) -> bool {
        let matches = self
            .dictation_transcribe
            .as_ref()
            .is_some_and(|(id, _)| *id == session_id);
        if matches {
            self.dictation_transcribe = None;
            self.snapshot.mode = VoiceMode::Idle;
            self.snapshot.phase = if error.is_some() {
                VoicePhase::Error
            } else {
                VoicePhase::Idle
            };
            self.snapshot.mic_active = false;
            self.snapshot.muted = false;
            self.snapshot.ptt_active = false;
            self.snapshot.turn_id = None;
            self.snapshot.status = None;
            self.snapshot.error = error;
        }
        matches
    }
}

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
            state: Mutex::new(AudioState {
                snapshot: VoiceSnapshot {
                    model: audio_cfg.tts_model,
                    input_mode: audio_cfg.voice_input_mode,
                    dictation_mode: audio_cfg.dictation_mode,
                    ..VoiceSnapshot::default()
                },
                mic_test: None,
                mic_test_starting: None,
                dictation: None,
                dictation_starting: None,
                dictation_transcribe: None,
                read_aloud: None,
                read_aloud_starting: None,
                call: None,
                call_connecting: None,
            }),
        })
    }

    fn alloc_id(&self) -> u64 {
        self.next_op_id.fetch_add(1, Ordering::Relaxed)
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
                crate::sync_tray_menu(handle);
                return Err(err);
            }
        };

        let stop_flag = Arc::new(AtomicBool::new(false));
        // Commit st.mic_test BEFORE spawning the capture thread so an immediate capture.read()
        // failure always finds test_id and clears active state cleanly without leaking.
        match self
            .state
            .lock()
            .unwrap()
            .commit_mic_test(test_id, stop_flag.clone())
        {
            MicTestCommit::Committed => {}
            MicTestCommit::Cancelled => {
                drop(capture);
                crate::sync_tray_menu(handle);
                return Ok(false);
            }
            MicTestCommit::Busy => {
                drop(capture);
                crate::sync_tray_menu(handle);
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
                    crate::sync_tray_menu(&t_handle);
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
            crate::sync_tray_menu(handle);
            return Err(Error::message("error.audio_device"));
        }

        crate::sync_tray_menu(handle);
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
            crate::sync_tray_menu(handle);
        }
        if had_active {
            let _ = handle.emit_to(
                "main",
                "voice-event",
                VoiceEvent::MicTestEnded { error: None },
            );
        }
    }

    fn reserve_read_aloud(&self, handle: &AppHandle) -> Result<(u64, CancellationToken)> {
        let op_id = self.alloc_id();
        let cancel = CancellationToken::new();
        let mut stopped_prev = false;
        {
            let mut st = self.state.lock().unwrap();
            if st.has_active_voice_session() {
                return Err(Error::message("error.voice_busy"));
            }
            if let Some(pending) = st.read_aloud_starting.take() {
                pending.cancel.cancel();
            }
            if let Some(ra) = st.read_aloud.take() {
                ra.cancel.cancel();
                ra.speaker.interrupt();
                ra.speaker.shutdown();
                st.snapshot.mode = VoiceMode::Idle;
                st.snapshot.phase = VoicePhase::Idle;
                st.snapshot.turn_id = None;
                st.snapshot.status = None;
                st.snapshot.error = None;
                stopped_prev = true;
            }
            st.read_aloud_starting = Some(PendingReadAloud {
                id: op_id,
                cancel: cancel.clone(),
            });
        }
        if stopped_prev {
            self.emit_state(handle);
        }
        Ok((op_id, cancel))
    }

    fn clear_read_aloud_reservation(&self, op_id: u64) {
        let mut st = self.state.lock().unwrap();
        if st.read_aloud_starting.as_ref().is_some_and(|p| p.id == op_id) {
            st.read_aloud_starting = None;
        }
    }

    pub async fn preview_voice(
        self: &Arc<Self>,
        handle: &AppHandle,
        model: FishTtsModel,
        voice_id: String,
        speed: f32,
    ) -> Result<()> {
        let (op_id, cancel) = self.reserve_read_aloud(handle)?;
        let key = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                self.clear_read_aloud_reservation(op_id);
                return Ok(());
            }
            res = self.load_fish_key() => match res {
                Ok(key) => key,
                Err(err) => {
                    self.clear_read_aloud_reservation(op_id);
                    return Err(err);
                }
            }
        };
        let mut settings = self.assistant.config.audio_settings();
        settings.tts_model = model;
        settings.voice_id = voice_id;
        settings.tts_speed = speed;
        if let Err(err) = settings.normalize() {
            self.clear_read_aloud_reservation(op_id);
            return Err(err);
        }
        let sample = self
            .assistant
            .config
            .language()
            .text("voice.preview_sample")
            .to_owned();
        self.launch_read_aloud(
            handle,
            op_id,
            cancel,
            key.as_str().to_owned(),
            settings,
            sample,
            None,
            None,
        )
        .await
    }

    pub async fn speak_turn(
        self: &Arc<Self>,
        handle: &AppHandle,
        turn_id: String,
        on_level: Channel<Response>,
    ) -> Result<VoiceSnapshot> {
        let (op_id, cancel) = self.reserve_read_aloud(handle)?;
        let key = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                self.clear_read_aloud_reservation(op_id);
                return Ok(self.snapshot());
            }
            res = self.load_fish_key() => match res {
                Ok(key) => key,
                Err(err) => {
                    self.clear_read_aloud_reservation(op_id);
                    return Err(err);
                }
            }
        };
        let settings = self.assistant.config.audio_settings();
        let raw_answer = match self.assistant.turn_answer(&turn_id) {
            Ok(ans) => ans,
            Err(err) => {
                self.clear_read_aloud_reservation(op_id);
                return Err(err);
            }
        };
        let language = self.assistant.config.language();
        let spoken = filter::prepare_read_aloud(&raw_answer, language, settings.expressive_cues);
        if spoken.trim().is_empty() {
            self.clear_read_aloud_reservation(op_id);
            return Err(Error::message("error.audio_empty_text"));
        }
        self.launch_read_aloud(
            handle,
            op_id,
            cancel,
            key.as_str().to_owned(),
            settings,
            spoken,
            Some(turn_id),
            Some(on_level),
        )
        .await?;
        Ok(self.snapshot())
    }

    #[allow(clippy::too_many_arguments)]
    async fn launch_read_aloud(
        self: &Arc<Self>,
        handle: &AppHandle,
        op_id: u64,
        cancel: CancellationToken,
        key: String,
        settings: AudioSettings,
        text: String,
        turn_id: Option<String>,
        on_level: Option<Channel<Response>>,
    ) -> Result<()> {
        let out_dev = settings.output_device.clone();
        let speaker_res = tokio::task::spawn_blocking(move || {
            SpeakerHandle::spawn(out_dev, None, None, on_level)
        })
        .await
        .map_err(|_| Error::message("error.worker"))?;
        let speaker = match speaker_res {
            Ok(s) => Arc::new(s),
            Err(err) => {
                self.clear_read_aloud_reservation(op_id);
                return Err(err);
            }
        };

        let committed = {
            let mut st = self.state.lock().unwrap();
            let valid = st.read_aloud_starting.as_ref().is_some_and(|p| p.id == op_id)
                && !cancel.is_cancelled()
                && !st.has_active_voice_session();
            if valid {
                st.read_aloud_starting = None;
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
                true
            } else {
                if st.read_aloud_starting.as_ref().is_some_and(|p| p.id == op_id) {
                    st.read_aloud_starting = None;
                }
                false
            }
        };
        if !committed {
            speaker.shutdown();
            return Ok(());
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

            if !cancel_clone.is_cancelled() && result.is_ok() && !speaker.has_failed() {
                speaker.drain(epoch).await;
            }
            let speaker_failed = speaker.has_failed();
            speaker.shutdown();

            let mut finish_err = None;
            if !cancel_clone.is_cancelled() {
                if let Err(err) = result {
                    finish_err = Some(err.0);
                } else if speaker_failed {
                    finish_err = Some(Message::new("error.audio_device"));
                }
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
            if let Some(pending) = st.read_aloud_starting.take() {
                pending.cancel.cancel();
            }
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
            crate::sync_tray_menu(handle);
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
                crate::sync_tray_menu(handle);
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

    fn fail_dictation(&self, handle: AppHandle, session_id: u64, error: Message) {
        let Some(active) = self.state.lock().unwrap().fail_dictation(session_id, error) else {
            return;
        };
        active.cancel.cancel();
        self.emit_state(&handle);
        crate::sync_tray_menu(&handle);
    }

    fn fail_connecting_call(&self, attempt_id: u64, handle: &AppHandle, error: Message) {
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
            crate::sync_tray_menu(handle);
        }
    }

    pub async fn start_voice_call(
        self: &Arc<Self>,
        handle: &AppHandle,
        profile_id: String,
        on_level: Channel<Response>,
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
        crate::sync_tray_menu(handle);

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

        // Connect Fish Audio Realtime ASR FIRST (cancellable in < 1 ms while mic is still closed!)
        let initial_mode = settings.voice_input_mode;
        let manual_ptt = initial_mode == VoiceInputMode::PushToTalk;
        let asr_ws = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(self.snapshot()),
            res = fish::connect_asr_realtime(key.as_str(), manual_ptt) => match res {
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
            Ok((capture, capture_latency_ms, speaker, render_cons, render_clear))
        })
        .await
        .map_err(|_| Error::message("error.worker"));

        let (capture, capture_latency_ms, speaker, render_cons, render_clear) = match io_res {
            Ok(Ok(tuple)) => tuple,
            Ok(Err(err)) | Err(err) => {
                tokio::spawn(close_asr_ws_gracefully(asr_ws));
                self.fail_connecting_call(attempt_id, handle, err.0.clone());
                return Err(err);
            }
        };

        let muted = Arc::new(AtomicBool::new(false));
        let ptt_active = Arc::new(AtomicBool::new(false));
        let mode_state = Arc::new(AtomicU64::new(pack_call_mode(0, initial_mode)));
        let (mode_tx, mode_rx) = watch::channel((0u64, initial_mode));
        let (interrupt_tx, interrupt_rx) = mpsc::channel::<()>(16);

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
            tokio::spawn(close_asr_ws_gracefully(asr_ws));
            return Ok(self.snapshot());
        }

        // Spawn Capture + DSP (`sonora` AEC3 + NS + AGC2 + `earshot` VAD) thread; roll back on Err
        let (asr_input_tx, asr_input_rx) = mpsc::channel::<AsrInputMsg>(64);
        let assistant_busy = Arc::new(AtomicBool::new(false));
        let dsp_cancel = cancel.clone();
        let dsp_muted = muted.clone();
        let dsp_ptt = ptt_active.clone();
        let dsp_mode = mode_state.clone();
        let dsp_speaker = speaker.clone();
        let dsp_assistant_busy = assistant_busy.clone();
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
                    dsp_interrupt,
                    asr_input_tx,
                    on_level,
                    enable_aec,
                    enable_barge_in,
                );
            })
            .is_err()
        {
            cancel.cancel();
            speaker.shutdown();
            tokio::spawn(close_asr_ws_gracefully(asr_ws));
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
            crate::sync_tray_menu(handle);
            return Err(Error::message("error.audio_device"));
        }

        self.emit_state(handle);
        crate::sync_tray_menu(handle);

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
                    initial_mode,
                    asr_ws,
                    asr_input_rx,
                    mode_rx,
                    interrupt_rx,
                    speaker,
                    assistant_busy,
                    cancel,
                )
                .await;
        });

        Ok(self.snapshot())
    }

    pub fn stop_voice_call(&self, handle: &AppHandle) -> VoiceSnapshot {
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

    pub fn set_call_input_mode(&self, handle: &AppHandle, mode: VoiceInputMode) -> VoiceSnapshot {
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
            let _ = handle.emit_to(
                "main",
                "voice-event",
                VoiceEvent::LiveCaption {
                    text: String::new(),
                    is_final: true,
                },
            );
            self.emit_state(handle);
        }
        self.snapshot()
    }

    pub fn voice_ptt_press(&self, handle: &AppHandle) -> VoiceSnapshot {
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
            crate::sync_tray_menu(handle);
        }
        // Unconditionally cancels BOTH active and Connecting calls (no-op if none)
        self.stop_voice_call(handle);
    }

    pub fn on_new_chat(&self, handle: &AppHandle) {
        self.stop_speech(handle);
        self.stop_voice_call(handle);
    }

    pub fn shutdown(&self, handle: &AppHandle) {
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

    #[allow(clippy::too_many_arguments)]
    async fn run_call_orchestrator(
        self: Arc<Self>,
        handle: AppHandle,
        profile_id: String,
        key: String,
        settings: AudioSettings,
        initial_mode: VoiceInputMode,
        asr_ws: fish::FishWsStream,
        asr_input_rx: mpsc::Receiver<AsrInputMsg>,
        mode_rx: watch::Receiver<(u64, VoiceInputMode)>,
        mut interrupt_rx: mpsc::Receiver<()>,
        speaker: Arc<SpeakerHandle>,
        assistant_busy: Arc<AtomicBool>,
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
        let mut speech_filter =
            filter::StreamSpeechFilter::new(self.assistant.config.language(), settings.expressive_cues);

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
                                  settings: &AudioSettings,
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
            let tail = if streamed_any_delta && !lagged_turn {
                speech_filter.finish()
            } else {
                // ISS-15 (non-streaming / OpenRouter retry) or lagged turn fallback
                let prepared = filter::prepare_read_aloud(
                    answer,
                    service.assistant.config.language(),
                    settings.expressive_cues,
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
                    settings.clone(),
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
                    if !settings.barge_in && active_turn_id.is_none() {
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
                    let block_asr_interrupt = should_block_asr_interrupt(
                        settings.barge_in,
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
                            if settings.barge_in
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
                                        settings.expressive_cues,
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
                                        let (tx, tok) = spawn_live_tts_task(
                                            self.clone(),
                                            handle.clone(),
                                            key.clone(),
                                            settings.clone(),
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
                                    settings.expressive_cues,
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
                                    &settings,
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
                                            &settings,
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
                                            settings.expressive_cues,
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

    fn finish_transcribe(
        &self,
        handle: &AppHandle,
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

async fn send_ws_binary(
    ws: &mut fish::FishWsStream,
    bin: Vec<u8>,
    cancel: &CancellationToken,
) -> bool {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => false,
        res = tokio::time::timeout(ASR_WS_SEND_TIMEOUT, ws.send(WsMsg::Binary(bin.into()))) => {
            matches!(res, Ok(Ok(())))
        }
    }
}

async fn send_asr_input(
    ws: &mut fish::FishWsStream,
    msg: &AsrInputMsg,
    cancel: &CancellationToken,
) -> bool {
    let frame = match msg {
        AsrInputMsg::Audio { data, .. } => fish::encode_asr_audio(data),
        AsrInputMsg::Finalize { .. } => fish::encode_asr_control("finalize"),
    };
    match frame {
        Ok(bin) => send_ws_binary(ws, bin, cancel).await,
        Err(_) => true,
    }
}

async fn close_asr_ws_gracefully(mut ws: fish::FishWsStream) {
    if let Ok(done) = fish::encode_asr_control("audio_done") {
        let _ = tokio::time::timeout(
            Duration::from_millis(150),
            ws.send(WsMsg::Binary(done.into())),
        )
        .await;
    }
    let _ = tokio::time::timeout(Duration::from_millis(150), ws.close(None)).await;
}

async fn emit_asr_fatal(
    asr_event_tx: &mpsc::Sender<AsrBridgeEvent>,
    cancel: &CancellationToken,
    msg: Message,
) {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {}
        _ = asr_event_tx.send(AsrBridgeEvent::Fatal(msg)) => {}
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_asr_transport(
    key: String,
    initial_mode: VoiceInputMode,
    initial_ws: fish::FishWsStream,
    asr_input_rx: mpsc::Receiver<AsrInputMsg>,
    asr_ctrl_rx: mpsc::Receiver<AsrCtrl>,
    mode_rx: watch::Receiver<(u64, VoiceInputMode)>,
    asr_event_tx: mpsc::Sender<AsrBridgeEvent>,
    cancel: CancellationToken,
) {
    run_asr_transport_with(
        initial_mode,
        initial_ws,
        asr_input_rx,
        asr_ctrl_rx,
        mode_rx,
        asr_event_tx,
        cancel,
        move |manual_ptt| {
            let key = key.clone();
            async move { fish::connect_asr_realtime(&key, manual_ptt).await }
        },
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn run_asr_transport_with<F, Fut>(
    initial_mode: VoiceInputMode,
    initial_ws: fish::FishWsStream,
    mut asr_input_rx: mpsc::Receiver<AsrInputMsg>,
    mut asr_ctrl_rx: mpsc::Receiver<AsrCtrl>,
    mut mode_rx: watch::Receiver<(u64, VoiceInputMode)>,
    asr_event_tx: mpsc::Sender<AsrBridgeEvent>,
    cancel: CancellationToken,
    mut connect_ws: F,
) where
    F: FnMut(bool) -> Fut,
    Fut: std::future::Future<Output = Result<fish::FishWsStream>>,
{
    let mut active_epoch = 0u64;
    let mut active_mode = initial_mode;
    let mut agent_speaking = false;
    let mut mode_closed = false;
    let mut asr_ws = Some(initial_ws);
    let mut keepalive = tokio::time::interval(Duration::from_secs(15));
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        let (latest_epoch, latest_mode) = *mode_rx.borrow();
        if asr_ws.is_none() || latest_mode != active_mode || latest_epoch != active_epoch {
            let mut pending_inputs = VecDeque::<AsrInputMsg>::new();
            loop {
                let (target_epoch, target_mode) = *mode_rx.borrow_and_update();
                if asr_ws.is_some() && target_mode == active_mode {
                    active_epoch = target_epoch;
                    break;
                }
                if let Some(old_ws) = asr_ws.take() {
                    close_asr_ws_gracefully(old_ws).await;
                }
                pending_inputs.retain(|msg| msg.epoch() == target_epoch);
                while let Ok(msg) = asr_input_rx.try_recv() {
                    if msg.epoch() == target_epoch {
                        if pending_inputs.len() >= MAX_RECONNECT_BUFFERED_INPUTS {
                            pending_inputs.pop_front();
                        }
                        pending_inputs.push_back(msg);
                    }
                }
                while let Ok(AsrCtrl::AgentSpeaking(speaking)) = asr_ctrl_rx.try_recv() {
                    agent_speaking = speaking;
                }

                let manual_ptt = target_mode == VoiceInputMode::PushToTalk;
                let connect_fut = connect_ws(manual_ptt);
                tokio::pin!(connect_fut);

                let mut superseded = false;
                let connect_res = loop {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return,
                        changed = mode_rx.changed(), if !mode_closed => {
                            match changed {
                                Ok(()) => {
                                    superseded = true;
                                    break None;
                                }
                                Err(_) => {
                                    mode_closed = true;
                                }
                            }
                        }
                        ctrl = asr_ctrl_rx.recv() => {
                            let Some(AsrCtrl::AgentSpeaking(speaking)) = ctrl else {
                                return;
                            };
                            agent_speaking = speaking;
                        }
                        msg = asr_input_rx.recv() => {
                            let Some(msg) = msg else {
                                if !cancel.is_cancelled() {
                                    emit_asr_fatal(
                                        &asr_event_tx,
                                        &cancel,
                                        Message::new("error.audio_device"),
                                    )
                                    .await;
                                }
                                return;
                            };
                            if msg.epoch() == target_epoch {
                                if pending_inputs.len() >= MAX_RECONNECT_BUFFERED_INPUTS {
                                    pending_inputs.pop_front();
                                }
                                pending_inputs.push_back(msg);
                            }
                        }
                        res = &mut connect_fut => break Some(res),
                    }
                };
                if superseded {
                    continue;
                }
                let Some(connect_res) = connect_res else {
                    return;
                };
                match connect_res {
                    Ok(mut new_ws) => {
                        if agent_speaking
                            && let Ok(frame) = fish::encode_asr_agent_speaking(true)
                            && !send_ws_binary(&mut new_ws, frame, &cancel).await
                        {
                            emit_asr_fatal(
                                &asr_event_tx,
                                &cancel,
                                Message::new("error.stream_interrupted"),
                            )
                            .await;
                            return;
                        }
                        while let Some(msg) = pending_inputs.pop_front() {
                            if msg.epoch() == target_epoch
                                && !send_asr_input(&mut new_ws, &msg, &cancel).await
                            {
                                emit_asr_fatal(
                                    &asr_event_tx,
                                    &cancel,
                                    Message::new("error.stream_interrupted"),
                                )
                                .await;
                                return;
                            }
                        }
                        active_epoch = target_epoch;
                        active_mode = target_mode;
                        asr_ws = Some(new_ws);
                        keepalive.reset();
                        break;
                    }
                    Err(err) => {
                        emit_asr_fatal(&asr_event_tx, &cancel, err.0).await;
                        return;
                    }
                }
            }
        }

        let ws = asr_ws.as_mut().expect("active ASR WebSocket");
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                if let Some(old_ws) = asr_ws.take() {
                    close_asr_ws_gracefully(old_ws).await;
                }
                return;
            }
            changed = mode_rx.changed(), if !mode_closed => {
                if changed.is_err() {
                    mode_closed = true;
                }
                // On Ok(()), loop top closes old WS and reconnects with the latest mode.
            }
            ctrl = asr_ctrl_rx.recv() => {
                let Some(AsrCtrl::AgentSpeaking(speaking)) = ctrl else {
                    if let Some(old_ws) = asr_ws.take() {
                        close_asr_ws_gracefully(old_ws).await;
                    }
                    return;
                };
                agent_speaking = speaking;
                if let Ok(frame) = fish::encode_asr_agent_speaking(speaking)
                    && !send_ws_binary(ws, frame, &cancel).await
                {
                    emit_asr_fatal(
                        &asr_event_tx,
                        &cancel,
                        Message::new("error.stream_interrupted"),
                    )
                    .await;
                    return;
                }
            }
            msg = asr_input_rx.recv() => {
                let Some(msg) = msg else {
                    if !cancel.is_cancelled() {
                        emit_asr_fatal(
                            &asr_event_tx,
                            &cancel,
                            Message::new("error.audio_device"),
                        )
                        .await;
                    }
                    return;
                };
                if msg.epoch() != active_epoch {
                    continue;
                }
                if !send_asr_input(ws, &msg, &cancel).await {
                    emit_asr_fatal(
                        &asr_event_tx,
                        &cancel,
                        Message::new("error.stream_interrupted"),
                    )
                    .await;
                    return;
                }
            }
            _ = keepalive.tick() => {
                if let Ok(ka) = fish::encode_asr_control("keepalive")
                    && !send_ws_binary(ws, ka, &cancel).await
                {
                    emit_asr_fatal(
                        &asr_event_tx,
                        &cancel,
                        Message::new("error.stream_interrupted"),
                    )
                    .await;
                    return;
                }
            }
            frame = ws.next() => {
                let Some(frame) = frame else {
                    if !cancel.is_cancelled() {
                        emit_asr_fatal(
                            &asr_event_tx,
                            &cancel,
                            Message::new("error.stream_interrupted"),
                        )
                        .await;
                    }
                    return;
                };
                match frame {
                    Ok(WsMsg::Binary(bin)) => {
                        if let Ok(ev) = fish::decode_asr_server_frame(&bin) {
                            let sent = tokio::select! {
                                biased;
                                _ = cancel.cancelled() => return,
                                res = asr_event_tx.send(AsrBridgeEvent::Event(ev)) => res.is_ok(),
                            };
                            if !sent {
                                return;
                            }
                        }
                    }
                    Ok(WsMsg::Close(_)) | Err(_) => {
                        if !cancel.is_cancelled() {
                            emit_asr_fatal(
                                &asr_event_tx,
                                &cancel,
                                Message::new("error.stream_interrupted"),
                            )
                            .await;
                        }
                        return;
                    }
                    _ => {}
                }
            }
        }
    }
}

enum TtsFeed {
    Text { text: String, flush: bool },
    Finish,
}

enum TtsTaskEvent {
    Finished {
        gen_id: u64,
        error: Option<Message>,
        speaker_failed: bool,
    },
}

trait LiveTtsSink: Send + Sync + 'static {
    fn on_speaking(&self);
    fn push(&self, pcm: Vec<i16>) -> bool;
    fn has_failed(&self) -> bool;
    fn drain(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>>;
}

struct SpeakerTtsSink {
    service: Arc<AudioService>,
    handle: AppHandle,
    speaker: Arc<SpeakerHandle>,
    epoch: u64,
}

impl LiveTtsSink for SpeakerTtsSink {
    fn on_speaking(&self) {
        self.service.update_state(&self.handle, |snap| {
            if snap.mode == VoiceMode::Call {
                snap.phase = VoicePhase::Speaking;
                snap.status = Some(Message::new("voice.state_speaking"));
            }
        });
    }

    fn push(&self, pcm: Vec<i16>) -> bool {
        self.speaker.push(self.epoch, pcm)
    }

    fn has_failed(&self) -> bool {
        self.speaker.has_failed()
    }

    fn drain(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.speaker.drain(self.epoch))
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_live_tts_task(
    service: Arc<AudioService>,
    handle: AppHandle,
    key: String,
    settings: AudioSettings,
    speaker: Arc<SpeakerHandle>,
    asr_ctrl_tx: mpsc::Sender<AsrCtrl>,
    tts_done_tx: mpsc::UnboundedSender<TtsTaskEvent>,
    gen_id: u64,
    cancel: CancellationToken,
) -> (mpsc::UnboundedSender<TtsFeed>, CancellationToken) {
    let (tx, rx) = mpsc::unbounded_channel::<TtsFeed>();
    let tok = cancel.clone();
    let epoch = speaker.current_epoch();
    let sink = SpeakerTtsSink {
        service,
        handle,
        speaker,
        epoch,
    };
    tokio::spawn(run_live_tts_session_with(
        rx,
        sink,
        asr_ctrl_tx,
        tts_done_tx,
        gen_id,
        cancel,
        LIVE_TTS_READ_TIMEOUT_STREAMING,
        LIVE_TTS_READ_TIMEOUT_FINISHING,
        async move { fish::connect_tts_live(&key, &settings).await },
    ));
    (tx, tok)
}

#[allow(clippy::too_many_arguments)]
async fn run_live_tts_session_with<S, Fut>(
    mut rx: mpsc::UnboundedReceiver<TtsFeed>,
    tts_sink: S,
    asr_ctrl_tx: mpsc::Sender<AsrCtrl>,
    tts_done_tx: mpsc::UnboundedSender<TtsTaskEvent>,
    gen_id: u64,
    cancel: CancellationToken,
    read_timeout_streaming: Duration,
    read_timeout_finishing: Duration,
    connect_fut: Fut,
) where
    S: LiveTtsSink,
    Fut: std::future::Future<Output = Result<fish::FishWsStream>>,
{
    let ws = tokio::select! {
        biased;
        _ = cancel.cancelled() => return,
        res = connect_fut => match res {
            Ok(ws) => ws,
            Err(err) => {
                let _ = tts_done_tx.send(TtsTaskEvent::Finished {
                    gen_id,
                    error: Some(err.0),
                    speaker_failed: tts_sink.has_failed(),
                });
                return;
            }
        },
    };

    let (mut sink, mut stream) = ws.split();
    let writer_cancel = cancel.child_token();
    let reader_cancel = cancel.child_token();
    let finish_sent = Arc::new(AtomicBool::new(false));
    let writer_failed = Arc::new(AtomicBool::new(false));

    let w_cancel = writer_cancel.clone();
    let w_reader_cancel = reader_cancel.clone();
    let w_finish = finish_sent.clone();
    let w_failed = writer_failed.clone();
    let writer = tokio::spawn(async move {
        while let Some(item) = tokio::select! {
            biased;
            _ = w_cancel.cancelled() => None,
            msg = rx.recv() => msg,
        } {
            match item {
                TtsFeed::Text { text, flush } => {
                    if let Ok(frame) = fish::encode_tts_text(&text)
                        && sink.send(WsMsg::Binary(frame.into())).await.is_err()
                    {
                        w_failed.store(true, Ordering::Release);
                        w_reader_cancel.cancel();
                        break;
                    }
                    if flush
                        && let Ok(f) = fish::encode_tts_control("flush")
                        && sink.send(WsMsg::Binary(f.into())).await.is_err()
                    {
                        w_failed.store(true, Ordering::Release);
                        w_reader_cancel.cancel();
                        break;
                    }
                }
                TtsFeed::Finish => {
                    w_finish.store(true, Ordering::Release);
                    if let Ok(stop) = fish::encode_tts_control("stop")
                        && sink.send(WsMsg::Binary(stop.into())).await.is_err()
                    {
                        w_failed.store(true, Ordering::Release);
                        w_reader_cancel.cancel();
                    }
                    break;
                }
            }
        }
        if w_cancel.is_cancelled()
            && !w_finish.load(Ordering::Acquire)
            && !w_failed.load(Ordering::Acquire)
            && let Ok(stop) = fish::encode_tts_control("stop")
        {
            let _ = tokio::time::timeout(
                Duration::from_millis(150),
                sink.send(WsMsg::Binary(stop.into())),
            )
            .await;
        }
    });

    let mut carry = None;
    let mut pcm = Vec::with_capacity(4096);
    let mut speaking_announced = false;
    let mut tts_error: Option<Message> = None;

    loop {
        let timeout_dur = if finish_sent.load(Ordering::Acquire) {
            read_timeout_finishing
        } else {
            read_timeout_streaming
        };
        let next = tokio::select! {
            biased;
            _ = reader_cancel.cancelled() => {
                if !cancel.is_cancelled() && writer_failed.load(Ordering::Acquire) {
                    tts_error = Some(Message::new("error.stream_interrupted"));
                }
                break;
            }
            timed = tokio::time::timeout(timeout_dur, stream.next()) => match timed {
                Ok(msg) => msg,
                Err(_) => {
                    tts_error = Some(Message::new("error.network_timeout"));
                    break;
                }
            },
        };
        let Some(frame_res) = next else {
            if !cancel.is_cancelled() {
                tts_error = Some(Message::new("error.stream_interrupted"));
            }
            break;
        };
        let frame = match frame_res {
            Ok(f) => f,
            Err(_) => {
                if !cancel.is_cancelled() {
                    tts_error = Some(Message::new("error.stream_interrupted"));
                }
                break;
            }
        };
        match frame {
            WsMsg::Binary(bin) => match fish::decode_tts_server_frame(&bin) {
                Ok(fish::TtsLiveFrame::Audio(bytes)) if !bytes.is_empty() => {
                    pcm.clear();
                    fish::decode_pcm16_bytes(&bytes, &mut carry, &mut pcm);
                    if !pcm.is_empty() {
                        if !speaking_announced {
                            speaking_announced = true;
                            let _ = asr_ctrl_tx.try_send(AsrCtrl::AgentSpeaking(true));
                            tts_sink.on_speaking();
                        }
                        if !tts_sink.push(pcm.clone()) {
                            break;
                        }
                    }
                }
                Ok(fish::TtsLiveFrame::Audio(_)) => {}
                Ok(fish::TtsLiveFrame::Finished) => break,
                Ok(fish::TtsLiveFrame::Error(_)) => {
                    tts_error = Some(Message::new("error.provider_stream"));
                    break;
                }
                Err(_) => {
                    tts_error = Some(Message::new("error.stream_event"));
                    break;
                }
            },
            WsMsg::Close(_) => {
                if !cancel.is_cancelled() {
                    tts_error = Some(Message::new("error.stream_interrupted"));
                }
                break;
            }
            WsMsg::Ping(_) | WsMsg::Pong(_) => continue,
            _ => {}
        }
    }

    // Never block waiting for the LLM if the reader exited early on error/timeout/close
    writer_cancel.cancel();
    let _ = tokio::time::timeout(Duration::from_millis(250), writer).await;

    if !cancel.is_cancelled() {
        if speaking_announced && tts_error.is_none() && !tts_sink.has_failed() {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {}
                _ = tts_sink.drain() => {}
            }
        }
        if !cancel.is_cancelled() {
            let speaker_failed = tts_sink.has_failed();
            if speaking_announced {
                let _ = asr_ctrl_tx.try_send(AsrCtrl::AgentSpeaking(false));
            }
            let _ = tts_done_tx.send(TtsTaskEvent::Finished {
                gen_id,
                error: tts_error,
                speaker_failed,
            });
        }
    }
}

fn compute_effective_aec_delay_ms(
    playback_latency_ms: u32,
    capture_latency_ms: u32,
    render_occupied_samples: usize,
) -> i32 {
    let queued_render_ms =
        ((render_occupied_samples * 1000) / PLAYBACK_SAMPLE_RATE as usize) as u32;
    playback_latency_ms
        .saturating_add(capture_latency_ms)
        .saturating_sub(queued_render_ms)
        .clamp(0, 400) as i32
}

#[allow(clippy::too_many_arguments)]
fn run_call_capture_dsp(
    mut capture: CaptureStream,
    capture_latency_ms: u32,
    mut render_cons: ringbuf::HeapCons<i16>,
    render_clear: Arc<AtomicBool>,
    cancel: CancellationToken,
    muted: Arc<AtomicBool>,
    ptt_active: Arc<AtomicBool>,
    mode_state: Arc<AtomicU64>,
    speaker: Arc<SpeakerHandle>,
    assistant_busy: Arc<AtomicBool>,
    interrupt_tx: mpsc::Sender<()>,
    asr_input_tx: mpsc::Sender<AsrInputMsg>,
    on_level: Channel<Response>,
    enable_aec: bool,
    enable_barge_in: bool,
) {
    let mut apm = if enable_aec {
        let cfg = ApmConfig {
            echo_canceller: Some(EchoCanceller::default()),
            noise_suppression: Some(NoiseSuppression::default()),
            gain_controller2: Some(make_agc2_config()),
            high_pass_filter: Some(HighPassFilter::default()),
            ..Default::default()
        };
        // Native 24 kHz render_config lets sonora's built-in PushSincResampler perform
        // anti-aliased 24 kHz -> 16 kHz resampling internally for AEC3!
        Some(
            AudioProcessing::builder()
                .config(cfg)
                .capture_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
                .render_config(ApmStreamConfig::new(PLAYBACK_SAMPLE_RATE, 1))
                .build(),
        )
    } else {
        None
    };

    let mut vad = earshot::Detector::default_boxed();
    let mut raw_frame = [0i16; CAPTURE_FRAME];
    let mut apm_in_queue = Vec::<i16>::with_capacity(512);
    let mut apm_out_queue = Vec::<i16>::with_capacity(512);
    let mut render_block_24k = [0i16; RENDER_APM_FRAME];
    let mut render_out_24k = [0i16; RENDER_APM_FRAME];
    let mut cap_out = [0i16; APM_FRAME];
    let mut vad_frame = [0i16; CAPTURE_FRAME];

    let mut pre_roll = VecDeque::<i16>::with_capacity(PRE_ROLL_SAMPLES + 512);
    let mut send_buf = Vec::<u8>::with_capacity(2048);
    let mut speech_hangover_frames: u32 = 0; // ~1.8s = 112 * 16ms frames
    let mut barge_in_frames: u32 = 0;
    let mut no_barge_in_gate = NoBargeInGate::new();
    let mut ptt_was_active = false;
    let mut ptt_post_roll_frames: u32 = 0;
    let mut local_epoch = unpack_call_mode(mode_state.load(Ordering::Acquire)).0;
    let mut was_muted = false;
    let mut last_meter = Instant::now();

    let (max_render_backlog, target_render_backlog) = PlaybackStream::render_tap_backlog_limits();

    // Flush any startup residue accumulated while APM/VAD initialized before capture started
    while render_cons.try_pop().is_some() {}

    while !cancel.is_cancelled() {
        if capture.read(&mut raw_frame).is_err() {
            break;
        }

        // Discard stale unplayed render reference immediately after Flush / barge-in
        if render_clear.swap(false, Ordering::AcqRel) {
            while render_cons.try_pop().is_some() {}
        } else if render_cons.occupied_len() > max_render_backlog {
            // Bound clock-skew drift so render reference stays well inside AEC3's delay window
            let excess = render_cons.occupied_len().saturating_sub(target_render_backlog);
            for _ in 0..excess {
                if render_cons.try_pop().is_none() {
                    break;
                }
            }
        }

        let is_muted = muted.load(Ordering::Acquire);
        if is_muted != was_muted {
            if let Some(ref mut proc) = apm {
                proc.set_capture_output_used(!is_muted);
            }
            if is_muted {
                apm_out_queue.clear();
                send_buf.clear();
                pre_roll.clear();
                speech_hangover_frames = 0;
                ptt_was_active = false;
                ptt_post_roll_frames = 0;
                barge_in_frames = 0;
                no_barge_in_gate.reset();
                speaker.set_ducked(false);
            }
            was_muted = is_muted;
        }

        // Always step Sonora WebRTC APM (AEC3 + NS + AGC2 + HPF) in 10 ms 1:1 render/capture pairs
        // (even during silence and while muted) so AEC3 never hits RenderUnderrun or loses alignment.
        if let Some(ref mut proc) = apm {
            let playback_latency_ms = speaker.playback_latency_ms();
            apm_in_queue.extend_from_slice(&raw_frame);
            while apm_in_queue.len() >= APM_FRAME {
                render_block_24k.fill(0);
                let _ = render_cons.pop_slice(&mut render_block_24k);
                let delay_ms = compute_effective_aec_delay_ms(
                    playback_latency_ms,
                    capture_latency_ms,
                    render_cons.occupied_len(),
                );
                let _ = proc.process_render_i16(&render_block_24k, &mut render_out_24k);
                let _ = proc.set_stream_delay_ms(delay_ms);

                let src: Vec<i16> = apm_in_queue.drain(..APM_FRAME).collect();
                let ok = proc.process_capture_i16(&src, &mut cap_out).is_ok();
                if !is_muted {
                    if ok {
                        apm_out_queue.extend_from_slice(&cap_out);
                    } else {
                        apm_out_queue.extend_from_slice(&src);
                    }
                }
            }
        } else {
            // Drain unused render samples so ringbuf stays clear
            while render_cons.try_pop().is_some() {}
            if !is_muted {
                apm_out_queue.extend_from_slice(&raw_frame);
            }
        }

        if is_muted {
            if last_meter.elapsed() >= Duration::from_millis(66) {
                last_meter = Instant::now();
                let _ = on_level.send(Response::new(silence_meter_frame().to_vec()));
            }
            continue;
        }

        while apm_out_queue.len() >= CAPTURE_FRAME {
            for (dst, val) in vad_frame.iter_mut().zip(apm_out_queue.drain(..CAPTURE_FRAME)) {
                *dst = val;
            }
            let score = vad.predict(vad_frame);
            let is_voice = score.is_voice();
            let strong_voice = score.as_f32() >= 0.72;
            let (cur_epoch, cur_mode) = unpack_call_mode(mode_state.load(Ordering::Acquire));
            if cur_epoch != local_epoch {
                local_epoch = cur_epoch;
                send_buf.clear();
                pre_roll.clear();
                speech_hangover_frames = 0;
                ptt_was_active = false;
                ptt_post_roll_frames = 0;
                barge_in_frames = 0;
                no_barge_in_gate.reset();
                speaker.set_ducked(false);
            }
            let ptt_mode = cur_mode == VoiceInputMode::PushToTalk;
            let speaking = speaker.is_playing();
            let block_handsfree_input = no_barge_in_gate.should_block(
                enable_barge_in,
                ptt_mode,
                speaking,
                assistant_busy.load(Ordering::Acquire),
                speaker.playback_latency_ms(),
                capture_latency_ms,
            );
            if block_handsfree_input {
                send_buf.clear();
                pre_roll.clear();
                speech_hangover_frames = 0;
                barge_in_frames = 0;
                speaker.set_ducked(false);
            }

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
                } else if barge_in_frames > 0 {
                    barge_in_frames = 0;
                    speaker.set_ducked(false);
                }
            } else if barge_in_frames > 0 {
                barge_in_frames = 0;
                speaker.set_ducked(false);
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
            } else if block_handsfree_input {
                ptt_was_active = false;
                ptt_post_roll_frames = 0;
                false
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
                    if asr_input_tx
                        .try_send(AsrInputMsg::Audio {
                            epoch: local_epoch,
                            data: chunk,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                if finalize_ptt_now {
                    if !send_buf.is_empty() {
                        let tail = std::mem::take(&mut send_buf);
                        let _ = asr_input_tx.try_send(AsrInputMsg::Audio {
                            epoch: local_epoch,
                            data: tail,
                        });
                    }
                    let _ = asr_input_tx.try_send(AsrInputMsg::Finalize { epoch: local_epoch });
                }
            } else if !send_buf.is_empty() {
                let tail = std::mem::take(&mut send_buf);
                let _ = asr_input_tx.try_send(AsrInputMsg::Audio {
                    epoch: local_epoch,
                    data: tail,
                });
            }

            if !speaking && last_meter.elapsed() >= Duration::from_millis(33) {
                last_meter = Instant::now();
                let meter = if block_handsfree_input {
                    silence_meter_frame()
                } else {
                    compute_meter_frame(1, is_voice, &vad_frame)
                };
                let _ = on_level.send(Response::new(meter.to_vec()));
            }
        }
    }
    speaker.set_ducked(false);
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
    fn pack_unpack_call_mode_round_trips_epoch_and_mode() {
        for epoch in [0u64, 1, 2, 42, 10_000, (1u64 << 62) - 1] {
            for mode in [VoiceInputMode::HandsFree, VoiceInputMode::PushToTalk] {
                let packed = pack_call_mode(epoch, mode);
                assert_eq!(unpack_call_mode(packed), (epoch, mode));
            }
        }
    }

    #[test]
    fn asr_input_msg_preserves_fifo_order_and_epoch_filtering() {
        let (tx, mut rx) = mpsc::channel::<AsrInputMsg>(8);
        tx.try_send(AsrInputMsg::Audio {
            epoch: 0,
            data: vec![1, 2],
        })
        .unwrap();
        tx.try_send(AsrInputMsg::Finalize { epoch: 0 }).unwrap();
        tx.try_send(AsrInputMsg::Audio {
            epoch: 1,
            data: vec![3, 4],
        })
        .unwrap();
        tx.try_send(AsrInputMsg::Finalize { epoch: 1 }).unwrap();

        let mut received = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            received.push(msg);
        }
        assert_eq!(
            received,
            vec![
                AsrInputMsg::Audio {
                    epoch: 0,
                    data: vec![1, 2],
                },
                AsrInputMsg::Finalize { epoch: 0 },
                AsrInputMsg::Audio {
                    epoch: 1,
                    data: vec![3, 4],
                },
                AsrInputMsg::Finalize { epoch: 1 },
            ]
        );
        let epoch_1: Vec<_> = received.into_iter().filter(|m| m.epoch() == 1).collect();
        assert_eq!(epoch_1.len(), 2);
        assert!(matches!(epoch_1[0], AsrInputMsg::Audio { epoch: 1, .. }));
        assert!(matches!(epoch_1[1], AsrInputMsg::Finalize { epoch: 1 }));
    }

    #[test]
    fn asr_transport_reconnects_on_midcall_mode_switch_restores_speaking_and_drops_stale_epochs() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let ws_url = format!("ws://{addr}");
            let (server_log_tx, mut server_log_rx) =
                mpsc::unbounded_channel::<(usize, String)>();

            let cfg_manual = fish::encode_asr_config(true).unwrap();
            let cfg_auto = fish::encode_asr_config(false).unwrap();
            let spk_true = fish::encode_asr_agent_speaking(true).unwrap();
            let audio_4 = fish::encode_asr_audio(&[7u8; 4]).unwrap();
            let audio_6 = fish::encode_asr_audio(&[9u8; 6]).unwrap();
            let audio_8 = fish::encode_asr_audio(&[5u8; 8]).unwrap();
            let fin_frame = fish::encode_asr_control("finalize").unwrap();
            let done_frame = fish::encode_asr_control("audio_done").unwrap();

            // MessagePack fixmap: {"type": "committed", "text": "Switched to auto"}
            let mut committed_frame = vec![0x82u8];
            for s in ["type", "committed", "text", "Switched to auto"] {
                committed_frame.push(0xa0 | (s.len() as u8));
                committed_frame.extend_from_slice(s.as_bytes());
            }

            // Mock Fish Realtime ASR server accepting multiple sequential WS connections.
            let server = tokio::spawn(async move {
                let mut conn_idx = 0usize;
                while let Ok((stream, _)) = listener.accept().await {
                    let idx = conn_idx;
                    conn_idx += 1;
                    let log_tx = server_log_tx.clone();
                    let cfg_manual = cfg_manual.clone();
                    let cfg_auto = cfg_auto.clone();
                    let spk_true = spk_true.clone();
                    let audio_4 = audio_4.clone();
                    let audio_6 = audio_6.clone();
                    let audio_8 = audio_8.clone();
                    let fin_frame = fin_frame.clone();
                    let done_frame = done_frame.clone();
                    let committed_frame = committed_frame.clone();
                    tokio::spawn(async move {
                        let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                            return;
                        };
                        while let Some(Ok(frame)) = ws.next().await {
                            let WsMsg::Binary(bin) = frame else { continue };
                            let slice = bin.as_ref();
                            let label = if slice == cfg_manual.as_slice() {
                                "config:manual:eager=false"
                            } else if slice == cfg_auto.as_slice() {
                                "config:auto:eager=true"
                            } else if slice == spk_true.as_slice() {
                                "agent_speaking:true"
                            } else if slice == audio_4.as_slice() {
                                "audio:4"
                            } else if slice == audio_6.as_slice() {
                                "audio:6"
                            } else if slice == audio_8.as_slice() {
                                "audio:8"
                            } else if slice == fin_frame.as_slice() {
                                "finalize"
                            } else if slice == done_frame.as_slice() {
                                "audio_done"
                            } else {
                                "other"
                            };
                            let _ = log_tx.send((idx, label.to_owned()));
                            if label == "audio:8" && idx == 1 {
                                let _ = ws
                                    .send(WsMsg::Binary(committed_frame.clone().into()))
                                    .await;
                            }
                            if label == "audio_done" {
                                break;
                            }
                        }
                    });
                }
            });

            let connect_mock = |url: String, manual_ptt: bool| async move {
                let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
                let cfg = fish::encode_asr_config(manual_ptt).unwrap();
                ws.send(WsMsg::Binary(cfg.into())).await.unwrap();
                Ok(ws)
            };

            let initial_ws = connect_mock(ws_url.clone(), true).await.unwrap();
            let (asr_input_tx, asr_input_rx) = mpsc::channel::<AsrInputMsg>(32);
            let (asr_ctrl_tx, asr_ctrl_rx) = mpsc::channel::<AsrCtrl>(16);
            let (mode_tx, mode_rx) = watch::channel((0u64, VoiceInputMode::PushToTalk));
            let (asr_event_tx, mut asr_event_rx) = mpsc::channel::<AsrBridgeEvent>(16);
            let cancel = CancellationToken::new();

            let url_for_reconnect = ws_url.clone();
            let transport = tokio::spawn(run_asr_transport_with(
                VoiceInputMode::PushToTalk,
                initial_ws,
                asr_input_rx,
                asr_ctrl_rx,
                mode_rx,
                asr_event_tx,
                cancel.clone(),
                move |manual_ptt| connect_mock(url_for_reconnect.clone(), manual_ptt),
            ));

            // 1. In PTT mode (epoch 0): send agent_speaking(true), audio, finalize
            asr_ctrl_tx.send(AsrCtrl::AgentSpeaking(true)).await.unwrap();
            asr_input_tx
                .send(AsrInputMsg::Audio {
                    epoch: 0,
                    data: vec![7u8; 4],
                })
                .await
                .unwrap();
            asr_input_tx
                .send(AsrInputMsg::Finalize { epoch: 0 })
                .await
                .unwrap();

            let mut conn0_events = Vec::new();
            while conn0_events.len() < 4 {
                let ev = tokio::time::timeout(Duration::from_secs(2), server_log_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
                conn0_events.push(ev);
            }
            assert_eq!(
                conn0_events,
                vec![
                    (0, "config:manual:eager=false".to_owned()),
                    (0, "agent_speaking:true".to_owned()),
                    (0, "audio:4".to_owned()),
                    (0, "finalize".to_owned()),
                ]
            );

            // 2. Switch mid-call PTT -> Auto (epoch 1), queue stale epoch-0 audio + fresh epoch-1 audio
            mode_tx.send_replace((1, VoiceInputMode::HandsFree));
            asr_input_tx
                .send(AsrInputMsg::Audio {
                    epoch: 0,
                    data: vec![9u8; 6],
                })
                .await
                .unwrap();
            asr_input_tx
                .send(AsrInputMsg::Audio {
                    epoch: 1,
                    data: vec![5u8; 8],
                })
                .await
                .unwrap();

            // Expect Committed event from conn #1
            let bridge = tokio::time::timeout(Duration::from_secs(2), asr_event_rx.recv())
                .await
                .unwrap()
                .unwrap();
            match bridge {
                AsrBridgeEvent::Event(fish::AsrRealtimeEvent::Committed { text, user_turn }) => {
                    assert_eq!(text, "Switched to auto");
                    assert!(user_turn);
                }
                _ => panic!("expected Committed event after Auto reconnect"),
            }

            // Collect server log entries for graceful close of conn #0 and setup of conn #1
            let mut rest = Vec::new();
            while let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(200), server_log_rx.recv()).await
            {
                rest.push(ev);
            }
            assert!(rest.contains(&(0, "audio_done".to_owned())));
            assert!(rest.contains(&(1, "config:auto:eager=true".to_owned())));
            assert!(rest.contains(&(1, "agent_speaking:true".to_owned())));
            assert!(rest.contains(&(1, "audio:8".to_owned())));
            // Stale epoch-0 audio (len 6) must NEVER reach conn #1
            assert!(!rest.contains(&(1, "audio:6".to_owned())));

            cancel.cancel();
            drop(asr_event_rx);
            drop(asr_ctrl_tx);
            tokio::time::timeout(Duration::from_secs(2), transport)
                .await
                .unwrap()
                .unwrap();
            server.abort();
        });
    }

    #[test]
    fn audio_state_reservations_block_concurrent_voice_sessions_and_reset_status() {
        let mut st = AudioState {
            snapshot: VoiceSnapshot::default(),
            mic_test: None,
            mic_test_starting: None,
            dictation: None,
            dictation_starting: None,
            dictation_transcribe: None,
            read_aloud: None,
            read_aloud_starting: None,
            call: None,
            call_connecting: None,
        };
        assert!(!st.has_active_voice_session());

        let tok = CancellationToken::new();
        st.call_connecting = Some(ConnectingCall {
            id: 1,
            cancel: tok.clone(),
        });
        assert!(st.has_active_voice_session());
        st.call_connecting = None;
        assert!(!st.has_active_voice_session());

        st.dictation_starting = Some((2, tok.clone()));
        assert!(st.has_active_voice_session());
        st.dictation_starting = None;

        st.dictation_transcribe = Some((3, tok));
        assert!(st.has_active_voice_session());
        st.dictation_transcribe = None;
        assert!(!st.has_active_voice_session());

        let mut snap = VoiceSnapshot {
            mode: VoiceMode::Call,
            phase: VoicePhase::Thinking,
            muted: false,
            status: Some(Message::new("voice.state_thinking")),
            ..VoiceSnapshot::default()
        };
        set_call_listening(&mut snap);
        assert_eq!(snap.phase, VoicePhase::Listening);
        assert_eq!(snap.status.as_ref().unwrap().key, "voice.state_listening");

        snap.muted = true;
        snap.phase = VoicePhase::Speaking;
        set_call_listening(&mut snap);
        assert_eq!(snap.phase, VoicePhase::Muted);
        assert_eq!(snap.status.as_ref().unwrap().key, "voice.state_muted");
    }

    #[test]
    fn asr_transport_emits_fatal_on_server_close_and_dsp_channel_drop() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            // Case 1: Server sends WsMsg::Close -> Fatal("error.stream_interrupted")
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let ws_url = format!("ws://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                if let Ok((stream, _)) = listener.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.close(None).await;
                }
            });
            let (ws, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();
            let (_in_tx, in_rx) = mpsc::channel::<AsrInputMsg>(8);
            let (_ctrl_tx, ctrl_rx) = mpsc::channel::<AsrCtrl>(8);
            let (_mode_tx, mode_rx) = watch::channel((0u64, VoiceInputMode::HandsFree));
            let (ev_tx, mut ev_rx) = mpsc::channel::<AsrBridgeEvent>(8);
            let cancel = CancellationToken::new();

            let transport = tokio::spawn(run_asr_transport_with(
                VoiceInputMode::HandsFree,
                ws,
                in_rx,
                ctrl_rx,
                mode_rx,
                ev_tx,
                cancel.clone(),
                |_| async { Err(Error::message("error.network_connect")) },
            ));
            let ev = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
                .await
                .unwrap()
                .unwrap();
            match ev {
                AsrBridgeEvent::Fatal(msg) => assert_eq!(msg.key, "error.stream_interrupted"),
                _ => panic!("expected Fatal on WS Close"),
            }
            tokio::time::timeout(Duration::from_secs(2), transport)
                .await
                .unwrap()
                .unwrap();
            server.abort();

            // Case 2: DSP capture thread drops asr_input_tx -> Fatal("error.audio_device")
            let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let ws_url2 = format!("ws://{}", listener2.local_addr().unwrap());
            let server2 = tokio::spawn(async move {
                if let Ok((stream, _)) = listener2.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    while ws.next().await.is_some() {}
                }
            });
            let (ws2, _) = tokio_tungstenite::connect_async(&ws_url2).await.unwrap();
            let (in_tx2, in_rx2) = mpsc::channel::<AsrInputMsg>(8);
            let (_ctrl_tx2, ctrl_rx2) = mpsc::channel::<AsrCtrl>(8);
            let (_mode_tx2, mode_rx2) = watch::channel((0u64, VoiceInputMode::HandsFree));
            let (ev_tx2, mut ev_rx2) = mpsc::channel::<AsrBridgeEvent>(8);
            let cancel2 = CancellationToken::new();

            let transport2 = tokio::spawn(run_asr_transport_with(
                VoiceInputMode::HandsFree,
                ws2,
                in_rx2,
                ctrl_rx2,
                mode_rx2,
                ev_tx2,
                cancel2,
                |_| async { Err(Error::message("error.network_connect")) },
            ));
            drop(in_tx2);
            let ev2 = tokio::time::timeout(Duration::from_secs(2), ev_rx2.recv())
                .await
                .unwrap()
                .unwrap();
            match ev2 {
                AsrBridgeEvent::Fatal(msg) => assert_eq!(msg.key, "error.audio_device"),
                _ => panic!("expected Fatal error.audio_device on DSP drop"),
            }
            tokio::time::timeout(Duration::from_secs(2), transport2)
                .await
                .unwrap()
                .unwrap();
            server2.abort();
        });
    }

    struct MockTtsSink {
        speaking_called: Arc<AtomicBool>,
        failed: Arc<AtomicBool>,
        pushed_samples: Arc<AtomicU64>,
        fail_on_drain: bool,
        drain_entered: Option<Arc<tokio::sync::Notify>>,
        drain_release: Option<Arc<tokio::sync::Notify>>,
    }

    impl MockTtsSink {
        fn new(
            speaking_called: Arc<AtomicBool>,
            failed: Arc<AtomicBool>,
            pushed_samples: Arc<AtomicU64>,
        ) -> Self {
            Self {
                speaking_called,
                failed,
                pushed_samples,
                fail_on_drain: false,
                drain_entered: None,
                drain_release: None,
            }
        }
    }

    impl LiveTtsSink for MockTtsSink {
        fn on_speaking(&self) {
            self.speaking_called.store(true, Ordering::Release);
        }

        fn push(&self, pcm: Vec<i16>) -> bool {
            if self.failed.load(Ordering::Acquire) {
                return false;
            }
            self.pushed_samples
                .fetch_add(pcm.len() as u64, Ordering::Relaxed);
            true
        }

        fn has_failed(&self) -> bool {
            self.failed.load(Ordering::Acquire)
        }

        fn drain(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
            Box::pin(async move {
                if let Some(entered) = &self.drain_entered {
                    entered.notify_waiters();
                }
                if let Some(release) = &self.drain_release {
                    release.notified().await;
                }
                if self.fail_on_drain {
                    self.failed.store(true, Ordering::Release);
                }
            })
        }
    }

    #[test]
    fn live_tts_error_ws_close_and_timeout_recover_without_writer_deadlock() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            // Helper to build a tiny msgpack fixmap of string->string pairs
            let msgpack_str_map = |pairs: &[(&str, &str)]| -> Vec<u8> {
                let mut out = vec![0x80u8 | (pairs.len() as u8)];
                for &(k, v) in pairs {
                    out.push(0xa0 | (k.len() as u8));
                    out.extend_from_slice(k.as_bytes());
                    out.push(0xa0 | (v.len() as u8));
                    out.extend_from_slice(v.as_bytes());
                }
                out
            };

            // Case 1: Server sends finish(reason="error") BEFORE any audio while TtsFeed tx stays open
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}", listener.local_addr().unwrap());
            let finish_err_frame = msgpack_str_map(&[("event", "finish"), ("reason", "error")]);
            let srv = tokio::spawn(async move {
                if let Ok((stream, _)) = listener.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.send(WsMsg::Binary(finish_err_frame.into())).await;
                    let _ = ws.next().await;
                }
            });
            let (feed_tx, feed_rx) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx, _asr_ctrl_rx) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx, mut done_rx) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let sink = MockTtsSink::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            let cancel = CancellationToken::new();
            let task = tokio::spawn(run_live_tts_session_with(
                feed_rx,
                sink,
                asr_ctrl_tx,
                done_tx,
                7,
                cancel,
                Duration::from_secs(2),
                Duration::from_secs(2),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
                    Ok(ws)
                },
            ));
            // Keep feed_tx alive (simulating an LLM still streaming): task MUST exit promptly without deadlocking on writer.await!
            let _keep_alive = feed_tx;
            let ev = tokio::time::timeout(Duration::from_secs(2), done_rx.recv())
                .await
                .unwrap()
                .unwrap();
            match ev {
                TtsTaskEvent::Finished {
                    gen_id,
                    error,
                    speaker_failed,
                } => {
                    assert_eq!(gen_id, 7);
                    assert!(!speaker_failed);
                    assert_eq!(error.unwrap().key, "error.provider_stream");
                }
            }
            tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .unwrap()
                .unwrap();
            srv.abort();

            // Case 2: Server sends audio then abrupt Close -> agent_speaking(true) then (false) + stream_interrupted
            let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url2 = format!("ws://{}", listener2.local_addr().unwrap());
            // MessagePack fixmap: {"event": "audio", "audio": bin8([1,0,2,0])}
            let mut audio_frame = vec![0x82u8];
            audio_frame.push(0xa5);
            audio_frame.extend_from_slice(b"event");
            audio_frame.push(0xa5);
            audio_frame.extend_from_slice(b"audio");
            audio_frame.push(0xa5);
            audio_frame.extend_from_slice(b"audio");
            audio_frame.push(0xc4);
            audio_frame.push(4);
            audio_frame.extend_from_slice(&[1, 0, 2, 0]);
            let srv2 = tokio::spawn(async move {
                if let Ok((stream, _)) = listener2.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.send(WsMsg::Binary(audio_frame.into())).await;
                    let _ = ws.close(None).await;
                }
            });
            let (feed_tx2, feed_rx2) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx2, mut asr_ctrl_rx2) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx2, mut done_rx2) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let speaking2 = Arc::new(AtomicBool::new(false));
            let sink2 = MockTtsSink::new(
                speaking2.clone(),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            let task2 = tokio::spawn(run_live_tts_session_with(
                feed_rx2,
                sink2,
                asr_ctrl_tx2,
                done_tx2,
                8,
                CancellationToken::new(),
                Duration::from_secs(2),
                Duration::from_secs(2),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url2).await.unwrap();
                    Ok(ws)
                },
            ));
            let _keep_alive2 = feed_tx2;
            let ev2 = tokio::time::timeout(Duration::from_secs(2), done_rx2.recv())
                .await
                .unwrap()
                .unwrap();
            match ev2 {
                TtsTaskEvent::Finished { gen_id, error, .. } => {
                    assert_eq!(gen_id, 8);
                    assert_eq!(error.unwrap().key, "error.stream_interrupted");
                }
            }
            assert!(speaking2.load(Ordering::Acquire));
            assert!(matches!(
                asr_ctrl_rx2.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(true))
            ));
            assert!(matches!(
                asr_ctrl_rx2.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(false))
            ));
            tokio::time::timeout(Duration::from_secs(2), task2)
                .await
                .unwrap()
                .unwrap();
            srv2.abort();

            // Case 3: Stalled socket hits read timeout -> error.network_timeout
            let listener3 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url3 = format!("ws://{}", listener3.local_addr().unwrap());
            let srv3 = tokio::spawn(async move {
                if let Ok((stream, _)) = listener3.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    while ws.next().await.is_some() {}
                }
            });
            let (feed_tx3, feed_rx3) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx3, _asr_ctrl_rx3) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx3, mut done_rx3) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let sink3 = MockTtsSink::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            let task3 = tokio::spawn(run_live_tts_session_with(
                feed_rx3,
                sink3,
                asr_ctrl_tx3,
                done_tx3,
                9,
                CancellationToken::new(),
                Duration::from_millis(120),
                Duration::from_millis(120),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url3).await.unwrap();
                    Ok(ws)
                },
            ));
            let _keep_alive3 = feed_tx3;
            let ev3 = tokio::time::timeout(Duration::from_secs(2), done_rx3.recv())
                .await
                .unwrap()
                .unwrap();
            match ev3 {
                TtsTaskEvent::Finished { gen_id, error, .. } => {
                    assert_eq!(gen_id, 9);
                    assert_eq!(error.unwrap().key, "error.network_timeout");
                }
            }
            tokio::time::timeout(Duration::from_secs(2), task3)
                .await
                .unwrap()
                .unwrap();
            srv3.abort();
        });
    }

    #[test]
    fn live_tts_reports_speaker_failure_during_drain_and_aborts_on_cancel() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let msgpack_str_map = |pairs: &[(&str, &str)]| -> Vec<u8> {
                let mut out = vec![0x80u8 | (pairs.len() as u8)];
                for &(k, v) in pairs {
                    out.push(0xa0 | (k.len() as u8));
                    out.extend_from_slice(k.as_bytes());
                    out.push(0xa0 | (v.len() as u8));
                    out.extend_from_slice(v.as_bytes());
                }
                out
            };
            let make_audio_frame = || -> Vec<u8> {
                let mut f = vec![0x82u8];
                f.push(0xa5);
                f.extend_from_slice(b"event");
                f.push(0xa5);
                f.extend_from_slice(b"audio");
                f.push(0xa5);
                f.extend_from_slice(b"audio");
                f.push(0xc4);
                f.push(4);
                f.extend_from_slice(&[1, 0, 2, 0]);
                f
            };
            let finish_stop_frame = msgpack_str_map(&[("event", "finish"), ("reason", "stop")]);

            // Case 1: Speaker fails DURING drain().await after WS already sent finish(stop)
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}", listener.local_addr().unwrap());
            let audio_frame = make_audio_frame();
            let finish_frame = finish_stop_frame.clone();
            let srv = tokio::spawn(async move {
                if let Ok((stream, _)) = listener.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.send(WsMsg::Binary(audio_frame.into())).await;
                    let _ = ws.send(WsMsg::Binary(finish_frame.into())).await;
                    let _ = ws.next().await;
                }
            });
            let (feed_tx, feed_rx) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx, mut asr_ctrl_rx) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx, mut done_rx) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let mut sink = MockTtsSink::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            sink.fail_on_drain = true;
            let task = tokio::spawn(run_live_tts_session_with(
                feed_rx,
                sink,
                asr_ctrl_tx,
                done_tx,
                10,
                CancellationToken::new(),
                Duration::from_secs(2),
                Duration::from_secs(2),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
                    Ok(ws)
                },
            ));
            let _keep_alive = feed_tx;
            let ev = tokio::time::timeout(Duration::from_secs(2), done_rx.recv())
                .await
                .unwrap()
                .unwrap();
            match ev {
                TtsTaskEvent::Finished {
                    gen_id,
                    error,
                    speaker_failed,
                } => {
                    assert_eq!(gen_id, 10);
                    assert!(error.is_none());
                    assert!(
                        speaker_failed,
                        "speaker failure occurring during drain().await must be reported"
                    );
                }
            }
            assert!(matches!(
                asr_ctrl_rx.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(true))
            ));
            assert!(matches!(
                asr_ctrl_rx.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(false))
            ));
            tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .unwrap()
                .unwrap();
            srv.abort();

            // Case 2: Cancellation mid-drain exits promptly without duplicate AgentSpeaking(false) or Finished
            let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url2 = format!("ws://{}", listener2.local_addr().unwrap());
            let audio_frame2 = make_audio_frame();
            let finish_frame2 = finish_stop_frame;
            let srv2 = tokio::spawn(async move {
                if let Ok((stream, _)) = listener2.accept().await
                    && let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await
                {
                    let _ = ws.send(WsMsg::Binary(audio_frame2.into())).await;
                    let _ = ws.send(WsMsg::Binary(finish_frame2.into())).await;
                    let _ = ws.next().await;
                }
            });
            let (feed_tx2, feed_rx2) = mpsc::unbounded_channel::<TtsFeed>();
            let (asr_ctrl_tx2, mut asr_ctrl_rx2) = mpsc::channel::<AsrCtrl>(8);
            let (done_tx2, mut done_rx2) = mpsc::unbounded_channel::<TtsTaskEvent>();
            let drain_entered = Arc::new(tokio::sync::Notify::new());
            let drain_release = Arc::new(tokio::sync::Notify::new());
            let mut sink2 = MockTtsSink::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicU64::new(0)),
            );
            sink2.drain_entered = Some(drain_entered.clone());
            sink2.drain_release = Some(drain_release);
            let cancel2 = CancellationToken::new();
            let task2 = tokio::spawn(run_live_tts_session_with(
                feed_rx2,
                sink2,
                asr_ctrl_tx2,
                done_tx2,
                11,
                cancel2.clone(),
                Duration::from_secs(2),
                Duration::from_secs(2),
                async move {
                    let (ws, _) = tokio_tungstenite::connect_async(&url2).await.unwrap();
                    Ok(ws)
                },
            ));
            let _keep_alive2 = feed_tx2;
            tokio::time::timeout(Duration::from_secs(2), drain_entered.notified())
                .await
                .unwrap();
            cancel2.cancel();
            tokio::time::timeout(Duration::from_secs(2), task2)
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(
                asr_ctrl_rx2.try_recv(),
                Ok(AsrCtrl::AgentSpeaking(true))
            ));
            assert!(asr_ctrl_rx2.try_recv().is_err());
            assert!(done_rx2.try_recv().is_err());
            srv2.abort();
        });
    }

    #[test]
    fn barge_in_false_blocks_asr_interrupts_and_dsp_echo_tail() {
        let now = Instant::now();
        let future_guard = Some(now + Duration::from_millis(250));
        let expired_guard = Some(now - Duration::from_millis(10));

        // When barge_in is enabled, ASR interrupts are never blocked
        assert!(!should_block_asr_interrupt(
            true, true, true, true, future_guard, now
        ));
        // When barge_in is disabled, any active playback, turn, TTS, or post-playback guard blocks
        assert!(should_block_asr_interrupt(
            false, true, false, false, None, now
        ));
        assert!(should_block_asr_interrupt(
            false, false, true, false, None, now
        ));
        assert!(should_block_asr_interrupt(
            false, false, false, true, None, now
        ));
        assert!(should_block_asr_interrupt(
            false, false, false, false, future_guard, now
        ));
        assert!(!should_block_asr_interrupt(
            false, false, false, false, expired_guard, now
        ));

        // DSP NoBargeInGate: blocks during busy, speaking, and post-playback acoustic tail
        let mut gate = NoBargeInGate::new();
        assert!(!gate.should_block(false, false, false, false, 40, 20));
        assert!(gate.should_block(false, false, false, true, 40, 20)); // Thinking / ToolRunning
        assert!(gate.should_block(false, false, true, true, 40, 20)); // Speaking

        // Playback stops: must remain blocked for tail_ms = (40 + 20 + 220) = 280 ms -> 18 frames
        let mut blocked_tail_frames = 0;
        for _ in 0..40 {
            if gate.should_block(false, false, false, false, 40, 20) {
                blocked_tail_frames += 1;
            } else {
                break;
            }
        }
        assert_eq!(blocked_tail_frames, 18);
        assert!(!gate.should_block(false, false, false, false, 40, 20));

        // Explicit PTT mode and barge_in: true are never blocked by the hands-free no-barge-in gate
        assert!(!gate.should_block(false, true, true, true, 40, 20));
        assert!(!gate.should_block(true, false, true, true, 40, 20));
    }

    #[test]
    fn effective_aec_delay_subtracts_render_backlog_without_negative_clamp() {
        assert_eq!(compute_effective_aec_delay_ms(25, 20, 0), 45);
        assert_eq!(compute_effective_aec_delay_ms(25, 20, 240), 35); // 10 ms queued
        assert_eq!(compute_effective_aec_delay_ms(25, 20, 960), 5); // 40 ms queued
        assert_eq!(compute_effective_aec_delay_ms(25, 20, 1500), 0); // 62.5 ms -> clamped to 0, never negative
        assert_eq!(compute_effective_aec_delay_ms(300, 200, 0), 400); // upper clamp
    }

    #[test]
    fn dictation_mic_test_and_transcribe_ownership_prevent_races_and_clobbers() {
        let mut st = AudioState {
            snapshot: VoiceSnapshot::default(),
            mic_test: None,
            mic_test_starting: None,
            dictation: None,
            dictation_starting: None,
            dictation_transcribe: None,
            read_aloud: None,
            read_aloud_starting: None,
            call: None,
            call_connecting: None,
        };
        let settings = AudioSettings::default();

        // 1. Commit-first dictation allows immediate frame-0 failure to clean up completely
        let cancel1 = CancellationToken::new();
        st.dictation_starting = Some((1, cancel1.clone()));
        assert!(st.is_mic_active());
        let (_done_tx, done_rx) = watch::channel(false);
        assert!(st.commit_dictation(
            ActiveDictation {
                id: 1,
                cancel: cancel1,
                stop_after_frames: Arc::new(AtomicU32::new(u32::MAX)),
                samples: Arc::new(Mutex::new(Vec::new())),
                done_rx,
            },
            &settings,
            DictationMode::AutoStop,
        ));
        assert_eq!(st.snapshot.mode, VoiceMode::Dictation);
        assert_eq!(st.snapshot.phase, VoicePhase::Recording);
        assert!(st.fail_dictation(1, Message::new("error.audio_device")).is_some());
        assert!(st.dictation.is_none());
        assert_eq!(st.snapshot.mode, VoiceMode::Idle);
        assert_eq!(st.snapshot.phase, VoicePhase::Error);
        assert!(!st.is_mic_active());

        // 2. Cancelled mic test start returns Cancelled (not Busy) and never leaks is_mic_active()
        st.mic_test_starting = Some(10);
        assert!(st.is_mic_active());
        st.mic_test_starting = None; // simulated stop_mic_test during CaptureStream::open
        assert_eq!(
            st.commit_mic_test(10, Arc::new(AtomicBool::new(false))),
            MicTestCommit::Cancelled
        );
        assert!(st.mic_test.is_none());
        assert!(!st.is_mic_active());

        // Committed mic test clears cleanly on immediate capture failure
        st.mic_test_starting = Some(11);
        assert_eq!(
            st.commit_mic_test(11, Arc::new(AtomicBool::new(false))),
            MicTestCommit::Committed
        );
        assert!(st.is_mic_active());
        assert!(st.clear_mic_test(11));
        assert!(!st.is_mic_active());

        // 3. Atomic finish_transcribe never clobbers a newly started session after cancel
        let t_cancel = CancellationToken::new();
        st.dictation_transcribe = Some((20, t_cancel));
        st.snapshot.mode = VoiceMode::Dictation;
        st.snapshot.phase = VoicePhase::Transcribing;
        // Simulate cancel + brand-new call starting before old transcription finishes
        st.dictation_transcribe = None;
        st.snapshot.mode = VoiceMode::Call;
        st.snapshot.phase = VoicePhase::Listening;
        st.snapshot.mic_active = true;
        st.snapshot.error = None;
        assert!(!st.finish_transcribe(20, Some(Message::new("error.audio_empty"))));
        assert_eq!(st.snapshot.mode, VoiceMode::Call);
        assert_eq!(st.snapshot.phase, VoicePhase::Listening);
        assert!(st.snapshot.mic_active);
        assert!(st.snapshot.error.is_none());

        // 4. Owned finish_transcribe with error.audio_empty transitions atomically to Error
        st.dictation_transcribe = Some((21, CancellationToken::new()));
        st.snapshot.mode = VoiceMode::Dictation;
        st.snapshot.phase = VoicePhase::Transcribing;
        st.snapshot.mic_active = false;
        assert!(st.finish_transcribe(21, Some(Message::new("error.audio_empty"))));
        assert!(st.dictation_transcribe.is_none());
        assert_eq!(st.snapshot.mode, VoiceMode::Idle);
        assert_eq!(st.snapshot.phase, VoicePhase::Error);
        assert_eq!(st.snapshot.error.as_ref().unwrap().key, "error.audio_empty");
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
    fn sonora_apm_accepts_24k_render_stream_delay_mute_and_real_agc2_gain() {
        let cfg = ApmConfig {
            echo_canceller: Some(EchoCanceller::default()),
            noise_suppression: Some(NoiseSuppression::default()),
            gain_controller2: Some(make_agc2_config()),
            high_pass_filter: Some(HighPassFilter::default()),
            ..Default::default()
        };
        let mut apm = AudioProcessing::builder()
            .config(cfg)
            .capture_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
            .render_config(ApmStreamConfig::new(PLAYBACK_SAMPLE_RATE, 1))
            .build();

        apm.set_stream_delay_ms(50).unwrap();

        let render_tone: [i16; RENDER_APM_FRAME] = std::array::from_fn(|i| {
            ((i as f32 * 0.15).sin() * 4000.0).round() as i16
        });
        let render_silence = [0i16; RENDER_APM_FRAME];
        let mut render_out = [0i16; RENDER_APM_FRAME];
        let mut capture_out = [0i16; APM_FRAME];

        // Verify 24 kHz render + 16 kHz capture + mute transitions + continuous silence render work smoothly
        apm.set_capture_output_used(false);
        for _ in 0..10 {
            apm.process_render_i16(&render_tone, &mut render_out).unwrap();
            apm.process_capture_i16(&[0i16; APM_FRAME], &mut capture_out)
                .unwrap();
        }
        apm.set_capture_output_used(true);
        for _ in 0..10 {
            apm.process_render_i16(&render_silence, &mut render_out)
                .unwrap();
            apm.set_stream_delay_ms(50).unwrap();
            apm.process_capture_i16(&[200i16; APM_FRAME], &mut capture_out)
                .unwrap();
        }

        // Compare GainController2::default() (no-op) vs make_agc2_config() (AdaptiveDigital)
        // on a quiet burst after a low noise-floor preamble: active AGC2 must measurably amplify!
        let mut apm_noop = AudioProcessing::builder()
            .config(ApmConfig {
                gain_controller2: Some(GainController2::default()),
                high_pass_filter: Some(HighPassFilter::default()),
                ..Default::default()
            })
            .capture_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
            .render_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
            .build();
        let mut apm_active = AudioProcessing::builder()
            .config(ApmConfig {
                gain_controller2: Some(make_agc2_config()),
                high_pass_filter: Some(HighPassFilter::default()),
                ..Default::default()
            })
            .capture_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
            .render_config(ApmStreamConfig::new(CAPTURE_SAMPLE_RATE, 1))
            .build();

        let mut out_noop = [0i16; APM_FRAME];
        let mut out_active = [0i16; APM_FRAME];
        // Prime low room noise floor (400 ms of quiet floor)
        for _ in 0..40 {
            let silence = [0i16; APM_FRAME];
            apm_noop.process_capture_i16(&silence, &mut out_noop).unwrap();
            apm_active
                .process_capture_i16(&silence, &mut out_active)
                .unwrap();
        }

        let mut noop_sq = 0.0f64;
        let mut active_sq = 0.0f64;
        let mut sample_idx = 0usize;
        for _ in 0..60 {
            let mut cap_in = [0i16; APM_FRAME];
            for slot in &mut cap_in {
                let t = sample_idx as f32 / CAPTURE_SAMPLE_RATE as f32;
                let s = ((std::f32::consts::TAU * 220.0 * t).sin() * 0.55
                    + (std::f32::consts::TAU * 440.0 * t).sin() * 0.30
                    + (std::f32::consts::TAU * 880.0 * t).sin() * 0.15)
                    * 750.0;
                *slot = s.round() as i16;
                sample_idx += 1;
            }
            apm_noop.process_capture_i16(&cap_in, &mut out_noop).unwrap();
            apm_active
                .process_capture_i16(&cap_in, &mut out_active)
                .unwrap();
            for (&a, &b) in out_noop.iter().zip(out_active.iter()) {
                noop_sq += (a as f64) * (a as f64);
                active_sq += (b as f64) * (b as f64);
            }
        }
        let noop_rms = (noop_sq / (60 * APM_FRAME) as f64).sqrt();
        let active_rms = (active_sq / (60 * APM_FRAME) as f64).sqrt();
        assert!(
            active_rms > noop_rms * 1.5,
            "expected AGC2 adaptive_digital to amplify quiet signal over default: noop_rms={noop_rms:.1}, active_rms={active_rms:.1}"
        );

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
