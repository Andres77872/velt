use super::render_tap::{RenderTapGate, step_linear_fade};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::{
    HeapRb,
    traits::{Consumer, Observer, Producer, Split},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use velt_core::{
    Error, Result,
    audio::{AudioDeviceInfo, AudioDevices, CAPTURE_SAMPLE_RATE, PLAYBACK_SAMPLE_RATE},
};

fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_owned())
        .unwrap_or_else(|_| "Audio Device".to_owned())
}

pub fn list_devices() -> Result<AudioDevices> {
    let host = cpal::default_host();
    let default_in = host.default_input_device().map(|d| device_name(&d));
    let default_out = host.default_output_device().map(|d| device_name(&d));
    let mut permission_denied = false;

    let inputs = match host.input_devices() {
        Ok(devs) => devs
            .map(|d| {
                let name = device_name(&d);
                AudioDeviceInfo {
                    is_default: default_in.as_deref() == Some(name.as_str()),
                    id: name.clone(),
                    name,
                }
            })
            .collect(),
        Err(err) => {
            if matches!(err.kind(), cpal::ErrorKind::PermissionDenied) {
                permission_denied = true;
            }
            Vec::new()
        }
    };
    let outputs = host
        .output_devices()
        .map(|devs| {
            devs.map(|d| {
                let name = device_name(&d);
                AudioDeviceInfo {
                    is_default: default_out.as_deref() == Some(name.as_str()),
                    id: name.clone(),
                    name,
                }
            })
            .collect()
        })
        .unwrap_or_default();

    Ok(AudioDevices {
        inputs,
        outputs,
        permission_denied,
    })
}

fn is_fatal_stream_error(err: &cpal::Error) -> bool {
    !matches!(
        err.kind(),
        cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied
    )
}

pub struct CaptureStream {
    _stream: cpal::Stream,
    consumer: ringbuf::HeapCons<i16>,
    failed: Arc<AtomicBool>,
}

impl CaptureStream {
    fn open_device(device: cpal::Device) -> Result<Self> {
        let supported = device.default_input_config().map_err(|err| {
            if matches!(err.kind(), cpal::ErrorKind::PermissionDenied) {
                Error::message("error.mic_permission")
            } else {
                Error::message("error.audio_device")
            }
        })?;
        let in_rate = supported.sample_rate() as f64;
        let channels = supported.channels() as usize;
        let config: cpal::StreamConfig = supported.into();

        let rb = HeapRb::<i16>::new(CAPTURE_SAMPLE_RATE as usize * 2);
        let (mut producer, consumer) = rb.split();
        let failed = Arc::new(AtomicBool::new(false));
        let err_flag = failed.clone();

        let ratio = in_rate / CAPTURE_SAMPLE_RATE as f64;
        let mut phase = 0.0f64;

        let stream = device
            .build_input_stream(
                config,
                move |data: &[f32], _| {
                    let ch = channels.max(1);
                    let frames = data.len() / ch;
                    while (phase as usize) < frames {
                        // Box-average across each decimation window to suppress high-frequency aliasing
                        let start = phase as usize;
                        let end = ((phase + ratio).floor() as usize).clamp(start + 1, frames);
                        let mut acc = 0.0f32;
                        let mut count = 0usize;
                        for f in start..end {
                            let mut mono = 0.0f32;
                            for c in 0..ch {
                                mono += data[f * ch + c];
                            }
                            acc += mono / ch as f32;
                            count += 1;
                        }
                        let mono = if count > 0 { acc / count as f32 } else { 0.0 };
                        let sample = (mono.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                        let _ = producer.try_push(sample);
                        phase += ratio;
                    }
                    phase -= frames as f64;
                },
                move |err| {
                    if is_fatal_stream_error(&err) {
                        err_flag.store(true, Ordering::Relaxed);
                    }
                },
                None,
            )
            .map_err(|err| {
                if matches!(err.kind(), cpal::ErrorKind::PermissionDenied) {
                    Error::message("error.mic_permission")
                } else {
                    Error::message("error.audio_device")
                }
            })?;
        stream
            .play()
            .map_err(|_| Error::message("error.audio_device"))?;
        Ok(Self {
            _stream: stream,
            consumer,
            failed,
        })
    }

    pub fn open(device_id: Option<&str>) -> Result<Self> {
        let host = cpal::default_host();
        let requested = device_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|target| {
                host.input_devices()
                    .ok()
                    .and_then(|mut it| it.find(|d| device_name(d) == target))
            });
        if let Some(dev) = requested {
            match Self::open_device(dev) {
                Ok(stream) => return Ok(stream),
                Err(err) if err.0.key == "error.mic_permission" => return Err(err),
                Err(_) => {}
            }
        }
        let default_dev = host
            .default_input_device()
            .ok_or_else(|| Error::message("error.mic_missing"))?;
        Self::open_device(default_dev)
    }

    pub fn read(&mut self, buf: &mut [i16]) -> Result<()> {
        let mut filled = 0;
        while filled < buf.len() {
            if self.failed.load(Ordering::Relaxed) {
                return Err(Error::message("error.audio_device"));
            }
            let n = self.consumer.pop_slice(&mut buf[filled..]);
            filled += n;
            if filled < buf.len() {
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        Ok(())
    }

    pub fn latency_ms(&self) -> u32 {
        20
    }
}

pub struct PlaybackStream {
    _stream: cpal::Stream,
    producer: ringbuf::HeapProd<i16>,
    clear_flag: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
}

const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<CaptureStream>();
    assert_send::<PlaybackStream>();
};

impl PlaybackStream {
    pub fn open(device_id: Option<&str>) -> Result<Self> {
        Self::open_with_render_tap(device_id, None)
    }

    pub fn open_with_render_tap(
        device_id: Option<&str>,
        mut render_tap: Option<ringbuf::HeapProd<i16>>,
    ) -> Result<Self> {
        let host = cpal::default_host();
        let requested = device_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|target| {
                host.output_devices()
                    .ok()
                    .and_then(|mut it| it.find(|d| device_name(d) == target))
            });
        let (device, supported) =
            match requested.and_then(|d| d.default_output_config().ok().map(|cfg| (d, cfg))) {
                Some(pair) => pair,
                None => {
                    let def = host
                        .default_output_device()
                        .ok_or_else(|| Error::message("error.audio_device"))?;
                    let cfg = def
                        .default_output_config()
                        .map_err(|_| Error::message("error.audio_device"))?;
                    (def, cfg)
                }
            };

        let out_rate = supported.sample_rate() as f64;
        let channels = supported.channels() as usize;
        let config: cpal::StreamConfig = supported.into();

        // ~166 ms bounded playback ring buffer (4,000 samples @ 24 kHz): prevents burst overflow,
        // keeps AEC3 delay tightly bounded, and makes Pause/Stop/Barge-In immediately responsive.
        let rb = HeapRb::<i16>::new(PLAYBACK_SAMPLE_RATE as usize / 6);
        let (producer, mut consumer) = rb.split();
        let clear_flag = Arc::new(AtomicBool::new(false));
        let clear_cb = clear_flag.clone();
        let paused_flag = Arc::new(AtomicBool::new(false));
        let paused_cb = paused_flag.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let err_flag = failed.clone();

        let step = PLAYBACK_SAMPLE_RATE as f64 / out_rate;
        let fade_total = ((out_rate * 0.006) as usize).max(16);
        let mut frac = 0.0f64;
        let mut tap_gate = RenderTapGate::new();
        let mut curr = 0.0f32;
        let mut next = 0.0f32;
        let mut last_val = 0.0f32;
        let mut fade_start = 0.0f32;
        let mut fade_remaining = 0usize;
        let mut was_paused = false;

        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    if clear_cb.swap(false, Ordering::AcqRel) {
                        while consumer.try_pop().is_some() {}
                        curr = 0.0;
                        next = 0.0;
                        frac = 0.0;
                        if last_val.abs() > 1e-5 {
                            fade_start = last_val;
                            fade_remaining = fade_total;
                        } else {
                            tap_gate.reset();
                        }
                    }
                    let is_paused = paused_cb.load(Ordering::Acquire);
                    if is_paused && !was_paused && last_val.abs() > 1e-5 {
                        fade_start = last_val;
                        fade_remaining = fade_total;
                    }
                    was_paused = is_paused;

                    for frame in data.chunks_mut(channels.max(1)) {
                        let was_fading = fade_remaining > 0;
                        let val = if was_fading {
                            step_linear_fade(fade_start, &mut fade_remaining, fade_total)
                        } else if is_paused {
                            0.0
                        } else {
                            frac += step;
                            while frac >= 1.0 {
                                frac -= 1.0;
                                curr = next;
                                next = consumer
                                    .try_pop()
                                    .map(|s| s as f32 / 32768.0)
                                    .unwrap_or(0.0);
                            }
                            curr + (next - curr) * frac as f32
                        };
                        last_val = val;
                        for slot in frame.iter_mut() {
                            *slot = val;
                        }
                        // Tap exact rendered audio at 24 kHz DAC playout cadence ONLY while
                        // active audio is playing (plus a 10 ms tail) so idle silence never
                        // builds an acausal backlog ahead of TTS onset for AEC3.
                        let rendering_audio = was_fading
                            || (!is_paused
                                && (!consumer.is_empty()
                                    || curr.abs() > 1e-6
                                    || next.abs() > 1e-6));
                        if let Some(ref mut prod) = render_tap {
                            tap_gate.step(rendering_audio, val, step, |s| {
                                let _ = prod.try_push(s);
                            });
                        }
                    }
                },
                move |err| {
                    if is_fatal_stream_error(&err) {
                        err_flag.store(true, Ordering::Relaxed);
                    }
                },
                None,
            )
            .map_err(|_| Error::message("error.audio_device"))?;
        stream
            .play()
            .map_err(|_| Error::message("error.audio_device"))?;
        Ok(Self {
            _stream: stream,
            producer,
            clear_flag,
            paused_flag,
            failed,
        })
    }

    pub fn write(&mut self, samples: &[i16]) -> Result<()> {
        self.write_until(samples, || false).map(|_| ())
    }

    pub fn write_until(&mut self, samples: &[i16], abort: impl Fn() -> bool) -> Result<bool> {
        let mut off = 0;
        while off < samples.len() {
            if self.failed.load(Ordering::Relaxed) {
                return Err(Error::message("error.audio_device"));
            }
            if abort() {
                return Ok(false);
            }
            let pushed = self.producer.push_slice(&samples[off..]);
            off += pushed;
            if off < samples.len() {
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        Ok(true)
    }

    pub fn flush(&mut self) {
        self.clear_flag.store(true, Ordering::Release);
    }

    pub fn flush_with_fade(&mut self) {
        self.clear_flag.store(true, Ordering::Release);
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused_flag.store(paused, Ordering::Release);
    }

    pub fn drain(&mut self) {
        let _ = self.drain_until(|| false);
    }

    pub fn drain_until(&mut self, abort: impl Fn() -> bool) -> Result<bool> {
        let deadline = Instant::now() + Duration::from_millis(500);
        while !self.producer.is_empty() && Instant::now() < deadline {
            if self.failed.load(Ordering::Relaxed) {
                return Err(Error::message("error.audio_device"));
            }
            if abort() {
                self.flush_with_fade();
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if self.failed.load(Ordering::Relaxed) {
            return Err(Error::message("error.audio_device"));
        }
        if abort() {
            self.flush_with_fade();
            return Ok(false);
        }
        Ok(true)
    }

    pub fn latency_ms(&self) -> u32 {
        25
    }

    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    pub const fn render_tap_backlog_limits() -> (usize, usize) {
        // macOS taps right at CoreAudio DAC playout; keep standing backlog strictly causal.
        let max = (PLAYBACK_SAMPLE_RATE as usize * 40) / 1000; // 40 ms (960 samples)
        let target = (PLAYBACK_SAMPLE_RATE as usize * 10) / 1000; // 10 ms (240 samples = 1 APM frame)
        (max, target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fatal_error_filter_ignores_transient_cpal_notifications() {
        assert!(!is_fatal_stream_error(&cpal::Error::new(
            cpal::ErrorKind::DeviceChanged
        )));
        assert!(!is_fatal_stream_error(&cpal::Error::new(
            cpal::ErrorKind::Xrun
        )));
        assert!(!is_fatal_stream_error(&cpal::Error::new(
            cpal::ErrorKind::RealtimeDenied
        )));
        assert!(is_fatal_stream_error(&cpal::Error::new(
            cpal::ErrorKind::DeviceNotAvailable
        )));
        assert!(is_fatal_stream_error(&cpal::Error::new(
            cpal::ErrorKind::StreamInvalidated
        )));
        assert!(is_fatal_stream_error(&cpal::Error::new(
            cpal::ErrorKind::PermissionDenied
        )));
    }
}
