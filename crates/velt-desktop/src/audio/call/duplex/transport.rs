//! Live 3 uses caller PCM as its clock. Keep it independent of LLM and playback.
use super::super::asr::AsrInputMsg;
use futures_util::{SinkExt, stream::SplitSink};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, MissedTickBehavior, interval_at, timeout},
};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;
use velt_core::{
    Error, Result,
    audio::{
        VoiceInputMode,
        fish::{
            FishWsStream,
            duplex::{self, FRAME_BYTES, FRAME_MS},
        },
    },
};

pub(super) struct Microphone {
    pub inputs: mpsc::Receiver<AsrInputMsg>,
    pub mode: watch::Receiver<(u64, VoiceInputMode)>,
    pub muted: Arc<AtomicBool>,
    pub stopped: CancellationToken,
}

impl Microphone {
    fn next_frame(&mut self) -> Result<Vec<u8>> {
        // A blocked socket must not replay seconds of stale audio. Leave a
        // small margin for non-uniform capture callbacks.
        while self.inputs.len() > 4 {
            let _ = self.inputs.try_recv();
        }
        let mut frame = [0_u8; FRAME_BYTES];
        let epoch = self.mode.borrow().0;
        loop {
            match self.inputs.try_recv() {
                Ok(AsrInputMsg::Audio { epoch: e, data }) if e == epoch => {
                    if !self.muted.load(Ordering::Acquire) && !self.stopped.is_cancelled() {
                        frame[..data.len()].copy_from_slice(&data);
                    }
                    break;
                }
                // PTT release is followed by silence. There is no ASR
                // 'finalize' command in the Converse protocol.
                Ok(_) => continue,
                Err(mpsc::error::TryRecvError::Disconnected) if !self.stopped.is_cancelled() => {
                    return Err(Error::message("error.audio_device"));
                }
                Err(_) => break,
            }
        }
        duplex::audio(&frame)
    }
}

pub(super) async fn write_stream(
    mut sink: SplitSink<FishWsStream, Message>,
    mut microphone: Microphone,
    mut commands: mpsc::Receiver<Vec<u8>>,
    cancel: CancellationToken,
) -> Result<()> {
    let period = Duration::from_millis(FRAME_MS as u64);
    let mut clock = interval_at(Instant::now() + period, period);
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let result = loop {
        let bytes = tokio::select! {
            biased;
            _ = cancel.cancelled() => break Ok(()),
            _ = clock.tick() => match microphone.next_frame() {
                Ok(data) => data,
                Err(error) => break Err(error),
            },
            command = commands.recv() => match command {
                Some(data) => data,
                None => break Ok(()),
            },
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => break Ok(()),
            res = timeout(Duration::from_secs(5), sink.send(Message::Binary(bytes.into()))) => {
                if !matches!(res, Ok(Ok(()))) {
                    break Err(Error::message("error.stream_interrupted"));
                }
            }
        }
    };
    let _ = timeout(Duration::from_millis(300), sink.close()).await;
    result
}
