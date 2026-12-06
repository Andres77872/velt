use crate::{Error, Result};

/// Encode 16-bit signed little-endian mono PCM samples into an in-memory RIFF WAV byte buffer.
pub fn encode_pcm16_wav(samples: &[i16], sample_rate: u32) -> Result<Vec<u8>> {
    if samples.is_empty() {
        return Err(Error::message("error.audio_empty"));
    }
    if samples.len() > crate::audio::MAX_DICTATION_SAMPLES {
        return Err(Error::message("error.audio_too_long"));
    }
    let data_bytes = (samples.len() * 2) as u32;
    let chunk_size = 36u32.saturating_add(data_bytes);
    let byte_rate = sample_rate.saturating_mul(2);
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&chunk_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format = 1
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_44_byte_wav_header() {
        let wav = encode_pcm16_wav(&[0, 1000, -1000, 32767], 16_000).unwrap();
        assert_eq!(wav.len(), 44 + 8);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
    }

    #[test]
    fn rejects_empty_audio() {
        assert_eq!(
            encode_pcm16_wav(&[], 16_000).unwrap_err().0.key,
            "error.audio_empty"
        );
    }

    #[test]
    fn rejects_audio_exceeding_max_dictation_length() {
        let too_long = vec![0i16; crate::audio::MAX_DICTATION_SAMPLES + 1];
        assert_eq!(
            encode_pcm16_wav(&too_long, 16_000).unwrap_err().0.key,
            "error.audio_too_long"
        );
    }
}
