#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", target_os = "windows", test))]
mod render_tap;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{CaptureStream, PlaybackStream, list_devices};
#[cfg(target_os = "macos")]
pub use macos::{CaptureStream, PlaybackStream, list_devices};
#[cfg(target_os = "windows")]
pub use windows::{CaptureStream, PlaybackStream, list_devices};

#[cfg(test)]
mod common_tests {
    use super::PlaybackStream;
    use super::render_tap::{RENDER_TAP_TAIL_SAMPLES, RenderTapGate, step_linear_fade};
    use velt_core::audio::PLAYBACK_SAMPLE_RATE;

    #[test]
    fn linear_fade_ramps_smoothly_to_zero_without_step_clicks() {
        let total = 288usize; // 6 ms @ 48 kHz
        let mut remaining = total;
        let start = 0.8f32;
        let mut prev = start;
        let max_step = start / total as f32 + 1e-5;
        for _ in 0..total {
            let val = step_linear_fade(start, &mut remaining, total);
            assert!(val <= prev);
            assert!((prev - val) <= max_step);
            prev = val;
        }
        assert_eq!(remaining, 0);
        assert_eq!(prev, 0.0);
        assert_eq!(step_linear_fade(start, &mut remaining, total), 0.0);
    }

    #[test]
    fn render_tap_omits_idle_silence_and_flushes_short_tail() {
        let mut gate = RenderTapGate::new();
        let step = PLAYBACK_SAMPLE_RATE as f64 / 48_000.0; // 0.5 (48 kHz -> 24 kHz)
        let mut tapped = Vec::<i16>::new();

        // 500 ms of idle silence before TTS starts must push ZERO samples
        for _ in 0..24_000 {
            gate.step(false, 0.0, step, |s| tapped.push(s));
        }
        assert!(tapped.is_empty());

        // 40 ms of active audio @ 48 kHz = 1,920 frames -> 960 samples @ 24 kHz
        for _ in 0..1_920 {
            gate.step(true, 0.5, step, |s| tapped.push(s));
        }
        assert_eq!(tapped.len(), 960);
        assert!(tapped.iter().all(|&s| s > 15_000));

        // Returning to silence flushes exactly RENDER_TAP_TAIL_SAMPLES (10 ms) and stops
        tapped.clear();
        for _ in 0..24_000 {
            gate.step(false, 0.0, step, |s| tapped.push(s));
        }
        assert_eq!(tapped.len(), RENDER_TAP_TAIL_SAMPLES);
        assert!(tapped.iter().all(|&s| s == 0));

        // Reset clears active tail cleanly
        gate.step(true, 0.5, step, |_| {});
        gate.reset();
        tapped.clear();
        for _ in 0..1_000 {
            gate.step(false, 0.0, step, |s| tapped.push(s));
        }
        assert!(tapped.is_empty());
    }

    #[test]
    fn platform_render_tap_backlog_limits_stay_causal() {
        let (max_samples, target_samples) = PlaybackStream::render_tap_backlog_limits();
        assert!(target_samples >= 240); // >= 10 ms (1 RENDER_APM_FRAME)
        assert!(max_samples > target_samples);
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            assert_eq!(max_samples, 960); // 40 ms
            assert_eq!(target_samples, 240); // 10 ms
        }
        #[cfg(target_os = "linux")]
        {
            assert_eq!(max_samples, 2_880); // 120 ms (preserves 80 ms PA burst prefill)
            assert_eq!(target_samples, 960); // 40 ms
        }
    }
}
