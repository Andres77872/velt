use super::asr::AsrInputMsg;
use crate::{
    audio::{
        meter::{compute_meter_frame, silence_meter_frame},
        speaker::SpeakerHandle,
        state::unpack_call_mode,
    },
    audio_io::{CaptureStream, PlaybackStream},
};
use ringbuf::traits::{Consumer, Observer};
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
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::ipc::{Channel, Response};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use velt_core::audio::{
    CAPTURE_SAMPLE_RATE, PLAYBACK_SAMPLE_RATE, VoiceInputMode,
    fish::FISH_ASR_AUTO_SILENCE_TIMEOUT_MS,
};

pub(in crate::audio) const CAPTURE_FRAME: usize = earshot::FRAME_SIZE; // 256 samples = 16 ms @ 16 kHz
pub(in crate::audio) const APM_FRAME: usize = 160; // 10 ms @ 16 kHz
const RENDER_APM_FRAME: usize = 240; // 10 ms @ 24 kHz (resampled by sonora's PushSincResampler)
const PRE_ROLL_SAMPLES: usize = (CAPTURE_SAMPLE_RATE as usize * 300) / 1000; // 300 ms
const CALL_PTT_POST_ROLL_FRAMES: u32 = 14; // 14 * 16 ms = 224 ms tail on call PTT release
const CAPTURE_FRAME_MS: u32 = (CAPTURE_FRAME as u32 * 1000) / CAPTURE_SAMPLE_RATE; // 16 ms
// Same 80 ms onset as auto-stop dictation. The pre-roll retains these frames.
const VOICE_ONSET_FRAMES: u32 = 80u32.div_ceil(CAPTURE_FRAME_MS);
// Fish can confirm an interruption earlier. Wait for sustained voice before
// cutting off an answer on local acoustic evidence alone.
const LOCAL_INTERRUPT_FRAMES: u32 = 500u32.div_ceil(CAPTURE_FRAME_MS);
const SPEECH_HANGOVER_FRAMES: u32 = 115; // ~1.84 s of trailing audio after the last voiced frame
/// Extra frames streamed past the hangover while Fish still holds the turn open. Fish measures
/// end-of-turn silence in *received* audio, so the total trailing audio must exceed its auto
/// silence timeout (plus margin), or an utterance it is unsure about is never committed.
const COMMIT_WAIT_FRAMES: u32 =
    (FISH_ASR_AUTO_SILENCE_TIMEOUT_MS + 800).div_ceil(CAPTURE_FRAME_MS) - SPEECH_HANGOVER_FRAMES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandsFreeAction {
    /// Voice onset after idle: flush the pre-roll, then stream this frame.
    StartSending,
    /// Stream this frame (voice, hangover, or waiting for Fish to close the turn).
    Send,
    /// Not streaming: buffer this frame into the pre-roll.
    Idle,
}

/// Decides which hands-free capture frames are streamed to Fish realtime ASR.
struct HandsFreeSendGate {
    onset_frames: u32,
    hangover_frames: u32,
    commit_wait_frames: u32,
}

impl HandsFreeSendGate {
    const fn new() -> Self {
        Self {
            onset_frames: 0,
            hangover_frames: 0,
            commit_wait_frames: 0,
        }
    }

    fn reset(&mut self) {
        self.onset_frames = 0;
        self.hangover_frames = 0;
        self.commit_wait_frames = 0;
    }

    const fn is_sending(&self) -> bool {
        self.hangover_frames > 0 || self.commit_wait_frames > 0
    }

    fn step(&mut self, is_voice: bool, asr_turn_open: bool) -> HandsFreeAction {
        if is_voice {
            let onset = !self.is_sending();
            if onset {
                self.onset_frames += 1;
                if self.onset_frames < VOICE_ONSET_FRAMES {
                    return HandsFreeAction::Idle;
                }
                self.onset_frames = 0;
            }
            self.hangover_frames = SPEECH_HANGOVER_FRAMES;
            self.commit_wait_frames = 0;
            return if onset {
                HandsFreeAction::StartSending
            } else {
                HandsFreeAction::Send
            };
        }
        self.onset_frames = 0;
        if self.hangover_frames > 0 {
            self.hangover_frames -= 1;
            if self.hangover_frames == 0 && asr_turn_open {
                self.commit_wait_frames = COMMIT_WAIT_FRAMES;
            }
        } else if self.commit_wait_frames > 0 {
            self.commit_wait_frames = if asr_turn_open {
                self.commit_wait_frames - 1
            } else {
                0
            };
        }
        if self.is_sending() {
            HandsFreeAction::Send
        } else {
            HandsFreeAction::Idle
        }
    }
}

pub(in crate::audio) fn make_agc2_config() -> GainController2 {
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
pub(super) fn run_call_capture_dsp(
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
    asr_turn_open: Arc<AtomicBool>,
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
    let mut hands_free_gate = HandsFreeSendGate::new();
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
            let excess = render_cons
                .occupied_len()
                .saturating_sub(target_render_backlog);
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
                hands_free_gate.reset();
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
                // Mode switch reconnects Fish ASR, abandoning any turn the old socket held open
                asr_turn_open.store(false, Ordering::Release);
                send_buf.clear();
                pre_roll.clear();
                hands_free_gate.reset();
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
                hands_free_gate.reset();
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
                    if barge_in_frames >= LOCAL_INTERRUPT_FRAMES {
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
                match hands_free_gate.step(is_voice, asr_turn_open.load(Ordering::Acquire)) {
                    HandsFreeAction::StartSending => {
                        // Flush 300ms pre-roll so opening syllable isn't clipped!
                        for s in pre_roll.drain(..) {
                            send_buf.extend_from_slice(&s.to_le_bytes());
                        }
                        true
                    }
                    HandsFreeAction::Send => true,
                    HandsFreeAction::Idle => {
                        for &s in &vad_frame {
                            if pre_roll.len() >= PRE_ROLL_SAMPLES {
                                pre_roll.pop_front();
                            }
                            pre_roll.push_back(s);
                        }
                        false
                    }
                }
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

#[cfg(test)]
mod tests {
    use super::super::orchestrator::should_block_asr_interrupt;
    use super::*;

    #[test]
    fn barge_in_false_blocks_asr_interrupts_and_dsp_echo_tail() {
        let now = Instant::now();
        let future_guard = Some(now + Duration::from_millis(250));
        let expired_guard = Some(now - Duration::from_millis(10));

        // When barge_in is enabled, ASR interrupts are never blocked
        assert!(!should_block_asr_interrupt(
            true,
            true,
            true,
            true,
            future_guard,
            now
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
            false,
            false,
            false,
            false,
            future_guard,
            now
        ));
        assert!(!should_block_asr_interrupt(
            false,
            false,
            false,
            false,
            expired_guard,
            now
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
            apm.process_render_i16(&render_tone, &mut render_out)
                .unwrap();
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
            apm_noop
                .process_capture_i16(&silence, &mut out_noop)
                .unwrap();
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
            apm_noop
                .process_capture_i16(&cap_in, &mut out_noop)
                .unwrap();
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
    fn hands_free_gate_streams_trailing_audio_until_fish_closes_the_turn() {
        use HandsFreeAction::{Idle, Send, StartSending};

        let start = |gate: &mut HandsFreeSendGate| {
            for _ in 1..VOICE_ONSET_FRAMES {
                assert_eq!(gate.step(true, false), Idle);
            }
            assert_eq!(gate.step(true, false), StartSending);
        };
        let mut gate = HandsFreeSendGate::new();
        // Isolated short bursts separated by quiet must not accumulate.
        for _ in 0..10 {
            assert_eq!(gate.step(true, false), Idle);
            assert_eq!(gate.step(false, false), Idle);
        }

        // Fish committed during the hangover: stop when the hangover ends, as before.
        start(&mut gate);
        assert_eq!(gate.step(true, true), Send);
        for _ in 1..SPEECH_HANGOVER_FRAMES {
            assert_eq!(gate.step(false, false), Send);
        }
        assert_eq!(gate.step(false, false), Idle);

        // Fish still holds the turn open: trailing audio must cover its silence timeout, bounded.
        let mut gate = HandsFreeSendGate::new();
        start(&mut gate);
        let mut trailing_frames = 0u32;
        while gate.step(false, true) == Send {
            trailing_frames += 1;
            assert!(trailing_frames < 10_000, "gate never stopped");
        }
        let trailing_ms = trailing_frames * CAPTURE_FRAME_MS;
        assert!(
            trailing_ms > FISH_ASR_AUTO_SILENCE_TIMEOUT_MS,
            "{trailing_ms} ms"
        );
        assert!(
            trailing_ms <= FISH_ASR_AUTO_SILENCE_TIMEOUT_MS + 1000,
            "{trailing_ms} ms"
        );
        assert_eq!(gate.step(false, true), Idle);

        // Commit arrives while waiting: stop on the next frame, and a stale open flag
        // never restarts streaming without new voice.
        let mut gate = HandsFreeSendGate::new();
        start(&mut gate);
        for _ in 0..SPEECH_HANGOVER_FRAMES + 100 {
            assert_eq!(gate.step(false, true), Send);
        }
        assert_eq!(gate.step(false, false), Idle);
        assert_eq!(gate.step(false, true), Idle);

        // Voice resumes while waiting: keep streaming without a second pre-roll flush.
        let mut gate = HandsFreeSendGate::new();
        start(&mut gate);
        for _ in 0..SPEECH_HANGOVER_FRAMES + 10 {
            gate.step(false, true);
        }
        assert_eq!(gate.step(true, true), Send);
        for _ in 1..SPEECH_HANGOVER_FRAMES {
            assert_eq!(gate.step(false, false), Send);
        }
        assert_eq!(gate.step(false, false), Idle);

        // Reset (mute, mode switch, no-barge-in block) returns to idle immediately.
        let mut gate = HandsFreeSendGate::new();
        start(&mut gate);
        gate.reset();
        assert_eq!(gate.step(false, true), Idle);
        start(&mut gate);
    }
}
