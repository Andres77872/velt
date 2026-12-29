use super::render_tap::{RenderTapGate, step_linear_fade};
use cpal::{
    FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use ringbuf::{
    HeapRb,
    traits::{Consumer, Observer, Producer, Split},
};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use velt_core::{
    Error, Result,
    audio::{AudioDeviceInfo, AudioDevices, CAPTURE_SAMPLE_RATE, PLAYBACK_SAMPLE_RATE},
};

struct WakeSignal {
    lock: Mutex<u64>,
    cvar: Condvar,
}

impl WakeSignal {
    fn new() -> Self {
        Self {
            lock: Mutex::new(0),
            cvar: Condvar::new(),
        }
    }

    fn notify(&self) {
        if let Ok(mut seq) = self.lock.lock() {
            *seq = seq.wrapping_add(1);
            self.cvar.notify_one();
        }
    }

    fn wait_while(&self, timeout: Duration, should_wait: impl Fn() -> bool) {
        if let Ok(guard) = self.lock.lock()
            && should_wait()
        {
            let _ = self.cvar.wait_timeout(guard, timeout);
        }
    }
}

/// Runs a WASAPI enumeration/open call on a clean short-lived OS thread so COM apartment
/// state never pollutes Tokio's reused `spawn_blocking` thread pool (avoiding
/// `RPC_E_CHANGED_MODE` interactions with native file dialogs).
fn run_com_op<T: Send + 'static>(op: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    std::thread::Builder::new()
        .name("velt-win-audio".into())
        .spawn(op)
        .map_err(|_| Error::message("error.audio_device"))?
        .join()
        .map_err(|_| Error::message("error.audio_device"))?
}

fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_owned())
        .unwrap_or_else(|_| "Audio Device".to_owned())
}

fn is_permission_denied(err: &cpal::Error) -> bool {
    if matches!(err.kind(), cpal::ErrorKind::PermissionDenied) {
        return true;
    }
    // `cpal` 0.18 maps WASAPI `E_ACCESSDENIED` (`0x80070005`, Windows Microphone Privacy)
    // to `ErrorKind::BackendError` with the OS error description.
    let lower = err.to_string().to_ascii_lowercase();
    lower.contains("80070005")
        || lower.contains("access is denied")
        || lower.contains("acceso denegado")
        || lower.contains("permission denied")
}

fn map_capture_error(err: &cpal::Error) -> Error {
    if is_permission_denied(err) {
        Error::message("error.mic_permission")
    } else if matches!(err.kind(), cpal::ErrorKind::HostUnavailable) {
        Error::message("error.audio_unavailable")
    } else {
        Error::message("error.audio_device")
    }
}

fn map_playback_error(err: &cpal::Error) -> Error {
    if matches!(err.kind(), cpal::ErrorKind::HostUnavailable) {
        Error::message("error.audio_unavailable")
    } else {
        Error::message("error.audio_device")
    }
}

fn is_fatal_stream_error(err: &cpal::Error) -> bool {
    !matches!(
        err.kind(),
        cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied
    )
}

pub fn list_devices() -> Result<AudioDevices> {
    run_com_op(|| {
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
                if is_permission_denied(&err) {
                    permission_denied = true;
                } else if matches!(err.kind(), cpal::ErrorKind::HostUnavailable) {
                    return Err(Error::message("error.audio_unavailable"));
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
    })
}

fn build_capture_for<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    in_rate: f64,
    channels: usize,
    mut producer: ringbuf::HeapProd<i16>,
    wake: Arc<WakeSignal>,
    failed: Arc<AtomicBool>,
) -> std::result::Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ratio = in_rate / CAPTURE_SAMPLE_RATE as f64;
    let mut phase = 0.0f64;
    let err_wake = wake.clone();

    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let ch = channels.max(1);
            let frames = data.len() / ch;
            let mut pushed_any = false;
            while (phase as usize) < frames {
                // Box-average across each decimation window to suppress high-frequency aliasing.
                let start = phase as usize;
                let end = ((phase + ratio).floor() as usize).clamp(start + 1, frames);
                let mut acc = 0.0f32;
                let mut count = 0usize;
                for f in start..end {
                    let mut mono = 0.0f32;
                    for c in 0..ch {
                        mono += f32::from_sample(data[f * ch + c]);
                    }
                    acc += mono / ch as f32;
                    count += 1;
                }
                let mono = if count > 0 { acc / count as f32 } else { 0.0 };
                let sample = (mono.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                if producer.try_push(sample).is_ok() {
                    pushed_any = true;
                }
                phase += ratio;
            }
            phase -= frames as f64;
            if pushed_any {
                wake.notify();
            }
        },
        move |err| {
            if is_fatal_stream_error(&err) {
                failed.store(true, Ordering::Relaxed);
                err_wake.notify();
            }
        },
        None,
    )
}

pub struct CaptureStream {
    _stream: cpal::Stream,
    consumer: ringbuf::HeapCons<i16>,
    wake: Arc<WakeSignal>,
    failed: Arc<AtomicBool>,
}

impl CaptureStream {
    fn open_device(device: cpal::Device) -> Result<Self> {
        let supported = device
            .default_input_config()
            .map_err(|err| map_capture_error(&err))?;
        let in_rate = supported.sample_rate() as f64;
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        let rb = HeapRb::<i16>::new(CAPTURE_SAMPLE_RATE as usize * 2);
        let (producer, consumer) = rb.split();
        let wake = Arc::new(WakeSignal::new());
        let failed = Arc::new(AtomicBool::new(false));

        let stream_res = match sample_format {
            SampleFormat::F32 => build_capture_for::<f32>(
                &device,
                config,
                in_rate,
                channels,
                producer,
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::I16 => build_capture_for::<i16>(
                &device,
                config,
                in_rate,
                channels,
                producer,
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::U16 => build_capture_for::<u16>(
                &device,
                config,
                in_rate,
                channels,
                producer,
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::I32 => build_capture_for::<i32>(
                &device,
                config,
                in_rate,
                channels,
                producer,
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::I24 => build_capture_for::<cpal::I24>(
                &device,
                config,
                in_rate,
                channels,
                producer,
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::U24 => build_capture_for::<cpal::U24>(
                &device,
                config,
                in_rate,
                channels,
                producer,
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::F64 => build_capture_for::<f64>(
                &device,
                config,
                in_rate,
                channels,
                producer,
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::I8 => build_capture_for::<i8>(
                &device,
                config,
                in_rate,
                channels,
                producer,
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::U8 => build_capture_for::<u8>(
                &device,
                config,
                in_rate,
                channels,
                producer,
                wake.clone(),
                failed.clone(),
            ),
            _ => return Err(Error::message("error.audio_device")),
        };

        let stream = stream_res.map_err(|err| map_capture_error(&err))?;
        stream.play().map_err(|err| map_capture_error(&err))?;
        Ok(Self {
            _stream: stream,
            consumer,
            wake,
            failed,
        })
    }

    pub fn open(device_id: Option<&str>) -> Result<Self> {
        let target = device_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        run_com_op(move || {
            let host = cpal::default_host();
            let requested = target.as_deref().and_then(|name| {
                host.input_devices()
                    .ok()
                    .and_then(|mut it| it.find(|d| device_name(d) == name))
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
        })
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
                self.wake.wait_while(Duration::from_millis(20), || {
                    self.consumer.is_empty() && !self.failed.load(Ordering::Relaxed)
                });
            }
        }
        Ok(())
    }

    pub fn latency_ms(&self) -> u32 {
        20
    }
}

#[allow(clippy::too_many_arguments)]
fn build_playback_for<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    out_rate: f64,
    channels: usize,
    mut consumer: ringbuf::HeapCons<i16>,
    mut render_tap: Option<ringbuf::HeapProd<i16>>,
    clear_cb: Arc<AtomicBool>,
    paused_cb: Arc<AtomicBool>,
    wake: Arc<WakeSignal>,
    failed: Arc<AtomicBool>,
) -> std::result::Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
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
    let err_wake = wake.clone();

    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let mut consumed_any = false;
            if clear_cb.swap(false, Ordering::AcqRel) {
                while consumer.try_pop().is_some() {
                    consumed_any = true;
                }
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
                        next = match consumer.try_pop() {
                            Some(s) => {
                                consumed_any = true;
                                s as f32 / 32768.0
                            }
                            None => 0.0,
                        };
                    }
                    curr + (next - curr) * frac as f32
                };
                last_val = val;
                let out_sample = T::from_sample(val.clamp(-1.0, 1.0));
                for slot in frame.iter_mut() {
                    *slot = out_sample;
                }
                let rendering_audio = was_fading
                    || (!is_paused
                        && (!consumer.is_empty() || curr.abs() > 1e-6 || next.abs() > 1e-6));
                if let Some(ref mut prod) = render_tap {
                    tap_gate.step(rendering_audio, val, step, |s| {
                        let _ = prod.try_push(s);
                    });
                }
            }
            if consumed_any || consumer.is_empty() {
                wake.notify();
            }
        },
        move |err| {
            if is_fatal_stream_error(&err) {
                failed.store(true, Ordering::Relaxed);
                err_wake.notify();
            }
        },
        None,
    )
}

pub struct PlaybackStream {
    _stream: cpal::Stream,
    producer: ringbuf::HeapProd<i16>,
    clear_flag: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    wake: Arc<WakeSignal>,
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

    fn open_device(
        device: cpal::Device,
        render_tap: Option<ringbuf::HeapProd<i16>>,
    ) -> Result<Self> {
        let supported = device
            .default_output_config()
            .map_err(|err| map_playback_error(&err))?;
        let out_rate = supported.sample_rate() as f64;
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        // ~166 ms bounded playback ring buffer (4,000 samples @ 24 kHz): prevents burst overflow,
        // keeps AEC3 delay tightly bounded, and makes Pause/Stop/Barge-In immediately responsive.
        let rb = HeapRb::<i16>::new(PLAYBACK_SAMPLE_RATE as usize / 6);
        let (producer, consumer) = rb.split();
        let clear_flag = Arc::new(AtomicBool::new(false));
        let paused_flag = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(WakeSignal::new());
        let failed = Arc::new(AtomicBool::new(false));

        let stream_res = match sample_format {
            SampleFormat::F32 => build_playback_for::<f32>(
                &device,
                config,
                out_rate,
                channels,
                consumer,
                render_tap,
                clear_flag.clone(),
                paused_flag.clone(),
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::I16 => build_playback_for::<i16>(
                &device,
                config,
                out_rate,
                channels,
                consumer,
                render_tap,
                clear_flag.clone(),
                paused_flag.clone(),
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::U16 => build_playback_for::<u16>(
                &device,
                config,
                out_rate,
                channels,
                consumer,
                render_tap,
                clear_flag.clone(),
                paused_flag.clone(),
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::I32 => build_playback_for::<i32>(
                &device,
                config,
                out_rate,
                channels,
                consumer,
                render_tap,
                clear_flag.clone(),
                paused_flag.clone(),
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::I24 => build_playback_for::<cpal::I24>(
                &device,
                config,
                out_rate,
                channels,
                consumer,
                render_tap,
                clear_flag.clone(),
                paused_flag.clone(),
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::U24 => build_playback_for::<cpal::U24>(
                &device,
                config,
                out_rate,
                channels,
                consumer,
                render_tap,
                clear_flag.clone(),
                paused_flag.clone(),
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::F64 => build_playback_for::<f64>(
                &device,
                config,
                out_rate,
                channels,
                consumer,
                render_tap,
                clear_flag.clone(),
                paused_flag.clone(),
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::I8 => build_playback_for::<i8>(
                &device,
                config,
                out_rate,
                channels,
                consumer,
                render_tap,
                clear_flag.clone(),
                paused_flag.clone(),
                wake.clone(),
                failed.clone(),
            ),
            SampleFormat::U8 => build_playback_for::<u8>(
                &device,
                config,
                out_rate,
                channels,
                consumer,
                render_tap,
                clear_flag.clone(),
                paused_flag.clone(),
                wake.clone(),
                failed.clone(),
            ),
            _ => return Err(Error::message("error.audio_device")),
        };

        let stream = stream_res.map_err(|err| map_playback_error(&err))?;
        stream.play().map_err(|err| map_playback_error(&err))?;
        Ok(Self {
            _stream: stream,
            producer,
            clear_flag,
            paused_flag,
            wake,
            failed,
        })
    }

    pub fn open_with_render_tap(
        device_id: Option<&str>,
        render_tap: Option<ringbuf::HeapProd<i16>>,
    ) -> Result<Self> {
        let target = device_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        run_com_op(move || {
            let host = cpal::default_host();
            let requested = target.as_deref().and_then(|name| {
                host.output_devices()
                    .ok()
                    .and_then(|mut it| it.find(|d| device_name(d) == name))
            });
            let (device, tap) = match requested {
                Some(dev) => {
                    if dev.default_output_config().is_ok() {
                        (dev, render_tap)
                    } else {
                        let def = host
                            .default_output_device()
                            .ok_or_else(|| Error::message("error.audio_device"))?;
                        (def, render_tap)
                    }
                }
                None => {
                    let def = host
                        .default_output_device()
                        .ok_or_else(|| Error::message("error.audio_device"))?;
                    (def, render_tap)
                }
            };
            Self::open_device(device, tap)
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
                self.wake.wait_while(Duration::from_millis(20), || {
                    self.producer.is_full() && !self.failed.load(Ordering::Relaxed) && !abort()
                });
            }
        }
        Ok(true)
    }

    pub fn flush(&mut self) {
        self.clear_flag.store(true, Ordering::Release);
        self.wake.notify();
    }

    pub fn flush_with_fade(&mut self) {
        self.clear_flag.store(true, Ordering::Release);
        self.wake.notify();
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused_flag.store(paused, Ordering::Release);
        self.wake.notify();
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
            let remaining = deadline.saturating_duration_since(Instant::now());
            self.wake
                .wait_while(remaining.min(Duration::from_millis(20)), || {
                    !self.producer.is_empty() && !self.failed.load(Ordering::Relaxed) && !abort()
                });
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
        // WASAPI event-driven shared mode taps directly at DAC playout cadence; keep standing
        // backlog strictly causal for WebRTC AEC3.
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

    #[test]
    fn permission_denied_detects_wasapi_access_denied_hresult() {
        assert!(is_permission_denied(&cpal::Error::new(
            cpal::ErrorKind::PermissionDenied
        )));
        assert!(is_permission_denied(&cpal::Error::with_message(
            cpal::ErrorKind::BackendError,
            "Access is denied. (0x80070005)"
        )));
        assert!(!is_permission_denied(&cpal::Error::new(
            cpal::ErrorKind::DeviceBusy
        )));
    }
}
