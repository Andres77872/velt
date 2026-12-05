pub(super) const MACOS_RENDER_TAP_TAIL_SAMPLES: usize = 240; // 10 ms @ 24 kHz

pub(super) fn step_linear_fade(fade_start: f32, fade_remaining: &mut usize, fade_total: usize) -> f32 {
    if *fade_remaining == 0 || fade_total == 0 {
        return 0.0;
    }
    *fade_remaining -= 1;
    fade_start * (*fade_remaining as f32 / fade_total as f32)
}

pub(super) struct MacRenderTapGate {
    active: bool,
    tail_samples: usize,
    tap_frac: f64,
}

impl MacRenderTapGate {
    pub(super) const fn new() -> Self {
        Self {
            active: false,
            tail_samples: 0,
            tap_frac: 0.0,
        }
    }

    pub(super) fn reset(&mut self) {
        self.active = false;
        self.tail_samples = 0;
        self.tap_frac = 0.0;
    }

    pub(super) fn step<F: FnMut(i16)>(
        &mut self,
        rendering_audio: bool,
        val: f32,
        step: f64,
        mut emit: F,
    ) {
        if rendering_audio {
            if !self.active {
                self.active = true;
                self.tap_frac = 0.0;
            }
            self.tail_samples = MACOS_RENDER_TAP_TAIL_SAMPLES;
        }
        if !self.active {
            return;
        }
        self.tap_frac += step;
        while self.tap_frac >= 1.0 {
            self.tap_frac -= 1.0;
            let sample = (val.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            emit(sample);
            if !rendering_audio {
                if self.tail_samples > 0 {
                    self.tail_samples -= 1;
                }
                if self.tail_samples == 0 {
                    self.active = false;
                    self.tap_frac = 0.0;
                    break;
                }
            }
        }
    }
}
