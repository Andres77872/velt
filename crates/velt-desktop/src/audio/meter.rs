pub(super) fn silence_meter_frame() -> [u8; 12] {
    [0u8; 12]
}

pub(super) fn compute_meter_frame(source: u8, vad_active: bool, samples: &[i16]) -> [u8; 12] {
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
}
