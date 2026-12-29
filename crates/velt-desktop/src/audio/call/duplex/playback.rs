use crate::audio::speaker::SpeakerHandle;
use sonora_common_audio::push_sinc_resampler::PushSincResampler;
use velt_core::{
    Error, Result,
    audio::{
        CAPTURE_SAMPLE_RATE, PLAYBACK_SAMPLE_RATE,
        fish::{decode_pcm16_bytes, duplex::PLAYOUT_MS},
    },
};

const IN: usize = CAPTURE_SAMPLE_RATE as usize / 100;
const OUT: usize = PLAYBACK_SAMPLE_RATE as usize / 100;

/// One converter and jitter buffer per reply. The local device and AEC render
/// reference always run at 24 kHz, including when Fish negotiates 16 kHz.
pub(super) struct Playback {
    pub epoch: u64,
    converter: Option<PushSincResampler>,
    carry: Option<u8>,
    pending: Vec<i16>,
    buffer: Vec<i16>,
    primed: bool,
}

impl Playback {
    pub fn new(rate: u32, epoch: u64) -> Self {
        Self {
            epoch,
            converter: (rate == CAPTURE_SAMPLE_RATE).then(|| PushSincResampler::new(IN, OUT)),
            carry: None,
            pending: Vec::new(),
            buffer: Vec::new(),
            primed: false,
        }
    }

    pub fn feed(&mut self, speaker: &SpeakerHandle, data: &[u8], last: bool) -> Result<()> {
        if let Some(resampler) = &mut self.converter {
            decode_pcm16_bytes(data, &mut self.carry, &mut self.pending);
            if last {
                // Pad the last block and flush the filter delay.
                self.pending
                    .resize(self.pending.len().next_multiple_of(IN) + IN, 0);
            }
            let n = self.pending.len() / IN * IN;
            for block in self.pending[..n].chunks_exact(IN) {
                let mut dest = [0; OUT];
                resampler.resample_i16(block, &mut dest);
                self.buffer.extend_from_slice(&dest);
            }
            self.pending.drain(..n);
        } else {
            decode_pcm16_bytes(data, &mut self.carry, &mut self.buffer);
        }
        if !self.primed
            && !last
            && self.buffer.len() < PLAYBACK_SAMPLE_RATE as usize * PLAYOUT_MS as usize / 1000
        {
            return Ok(());
        }
        self.primed = true;
        if !self.buffer.is_empty()
            && !speaker.push(self.epoch, std::mem::take(&mut self.buffer))
            && speaker.has_failed()
        {
            return Err(Error::message("error.audio_device"));
        }
        Ok(())
    }
}
