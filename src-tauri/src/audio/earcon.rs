use crate::audio_io::PlaybackStream;
use velt_core::audio::PLAYBACK_SAMPLE_RATE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EarconKind {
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

pub(super) fn play_earcon_async(output_device: Option<String>, enabled: bool, kind: EarconKind) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earcon_synthesis_is_click_free_and_bounded() {
        for kind in [EarconKind::Start, EarconKind::Stop, EarconKind::Cancel] {
            let pcm = synthesize_earcon(kind);
            assert!(pcm.len() >= 1000 && pcm.len() <= 2000);
            // Raised-cosine envelope starts and ends at exact zero (zero pops/clicks)
            assert_eq!(pcm[0], 0);
            assert_eq!(*pcm.last().unwrap(), 0);
            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            assert!(
                peak > 500 && peak < 4000,
                "unexpected peak {peak} for {kind:?}"
            );
        }
    }
}
