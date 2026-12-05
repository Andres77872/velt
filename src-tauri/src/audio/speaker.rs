use super::meter::{compute_meter_frame, silence_meter_frame};
use crate::audio_io::PlaybackStream;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::ipc::{Channel, Response};
use tokio::sync::{mpsc, oneshot};
use velt_core::{Error, Result};

enum SpeakerCmd {
    Chunk(u64, Vec<i16>),
    Drain(u64, oneshot::Sender<()>),
    Flush(u64),
}

pub(super) struct SpeakerHandle {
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
    pub(super) fn spawn(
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

                let do_flush =
                    |stream: &mut PlaybackStream, target_epoch: u64, flushed: &mut u64| {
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

    pub(super) fn current_epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub(super) fn push(&self, epoch: u64, pcm: Vec<i16>) -> bool {
        if epoch != self.epoch.load(Ordering::Acquire)
            || self.stop.load(Ordering::Relaxed)
            || self.failed.load(Ordering::Acquire)
        {
            return false;
        }
        self.tx.send(SpeakerCmd::Chunk(epoch, pcm)).is_ok()
    }

    pub(super) fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    pub(super) fn set_ducked(&self, ducked: bool) {
        self.ducked.store(ducked, Ordering::Release);
    }

    pub(super) fn interrupt(&self) {
        let next = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.paused.store(false, Ordering::Release);
        self.render_clear.store(true, Ordering::Release);
        let _ = self.tx.send(SpeakerCmd::Flush(next));
    }

    pub(super) async fn drain(&self, epoch: u64) {
        if self.failed.load(Ordering::Acquire) || self.stop.load(Ordering::Relaxed) {
            return;
        }
        let (tx, rx) = oneshot::channel();
        if self.tx.send(SpeakerCmd::Drain(epoch, tx)).is_ok() {
            let _ = rx.await;
        }
    }

    pub(super) fn is_playing(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub(super) fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub(super) fn playback_latency_ms(&self) -> u32 {
        self.playback_latency_ms.load(Ordering::Relaxed)
    }

    pub(super) fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        self.paused.store(false, Ordering::Release);
        self.render_clear.store(true, Ordering::Release);
        let next = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send(SpeakerCmd::Flush(next));
    }
}
