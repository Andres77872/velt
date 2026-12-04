use velt_core::{
    Error, Result,
    audio::{AudioDeviceInfo, AudioDevices, CAPTURE_SAMPLE_RATE, PLAYBACK_SAMPLE_RATE},
};

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use libloading::Library;
    use std::{
        ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
        ptr,
        sync::{Mutex, OnceLock},
        time::{Duration, Instant},
    };

    const PA_SAMPLE_S16LE: c_int = 3;
    const PA_STREAM_PLAYBACK: c_int = 1;
    const PA_STREAM_RECORD: c_int = 2;
    const PA_CONTEXT_READY: c_int = 4;
    const PA_CONTEXT_FAILED: c_int = 5;
    const PA_CONTEXT_TERMINATED: c_int = 6;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PaSampleSpec {
        format: c_int,
        rate: u32,
        channels: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PaBufferAttr {
        maxlength: u32,
        tlength: u32,
        prebuf: u32,
        minreq: u32,
        fragsize: u32,
    }

    // Minimal prefix of pa_source_info / pa_sink_info (stable PulseAudio ABI since 0.9)
    #[repr(C)]
    struct PaDeviceInfoPrefix {
        name: *const c_char,
        index: u32,
        description: *const c_char,
    }

    #[repr(C)]
    struct PaServerInfoPrefix {
        user_name: *const c_char,
        host_name: *const c_char,
        server_version: *const c_char,
        server_name: *const c_char,
        sample_spec: PaSampleSpec,
        default_sink_name: *const c_char,
        default_source_name: *const c_char,
    }

    type PaSimpleNew = unsafe extern "C" fn(
        server: *const c_char,
        name: *const c_char,
        dir: c_int,
        dev: *const c_char,
        stream_name: *const c_char,
        ss: *const PaSampleSpec,
        map: *const c_void,
        attr: *const PaBufferAttr,
        error: *mut c_int,
    ) -> *mut c_void;
    type PaSimpleRead =
        unsafe extern "C" fn(s: *mut c_void, data: *mut c_void, bytes: usize, error: *mut c_int) -> c_int;
    type PaSimpleWrite =
        unsafe extern "C" fn(s: *mut c_void, data: *const c_void, bytes: usize, error: *mut c_int) -> c_int;
    type PaSimpleFlush = unsafe extern "C" fn(s: *mut c_void, error: *mut c_int) -> c_int;
    type PaSimpleDrain = unsafe extern "C" fn(s: *mut c_void, error: *mut c_int) -> c_int;
    type PaSimpleFree = unsafe extern "C" fn(s: *mut c_void);

    struct PulseSimpleApi {
        _lib: Library,
        new: PaSimpleNew,
        read: PaSimpleRead,
        write: PaSimpleWrite,
        flush: PaSimpleFlush,
        drain: PaSimpleDrain,
        free: PaSimpleFree,
    }

    // SAFETY: PulseAudio simple symbols are thread-safe function pointers bound to a leaked-lifetime Library.
    unsafe impl Send for PulseSimpleApi {}
    unsafe impl Sync for PulseSimpleApi {}

    static SIMPLE_API: OnceLock<std::result::Result<PulseSimpleApi, ()>> = OnceLock::new();

    fn simple_api() -> Result<&'static PulseSimpleApi> {
        let entry = SIMPLE_API.get_or_init(|| unsafe {
            let lib = Library::new("libpulse-simple.so.0")
                .or_else(|_| Library::new("libpulse-simple.so"))
                .map_err(|_| ())?;
            let new = *lib.get::<PaSimpleNew>(b"pa_simple_new\0").map_err(|_| ())?;
            let read = *lib.get::<PaSimpleRead>(b"pa_simple_read\0").map_err(|_| ())?;
            let write = *lib.get::<PaSimpleWrite>(b"pa_simple_write\0").map_err(|_| ())?;
            let flush = *lib.get::<PaSimpleFlush>(b"pa_simple_flush\0").map_err(|_| ())?;
            let drain = *lib.get::<PaSimpleDrain>(b"pa_simple_drain\0").map_err(|_| ())?;
            let free = *lib.get::<PaSimpleFree>(b"pa_simple_free\0").map_err(|_| ())?;
            Ok(PulseSimpleApi {
                _lib: lib,
                new,
                read,
                write,
                flush,
                drain,
                free,
            })
        });
        entry
            .as_ref()
            .map_err(|_| Error::message("error.audio_unavailable"))
    }

    struct EnumState {
        done: bool,
        default_source: Option<String>,
        default_sink: Option<String>,
        inputs: Vec<(String, String, bool)>,
        outputs: Vec<(String, String)>,
    }

    unsafe extern "C" fn server_info_cb(
        _ctx: *mut c_void,
        info: *const PaServerInfoPrefix,
        userdata: *mut c_void,
    ) {
        let state = unsafe { &*(userdata as *const Mutex<EnumState>) };
        if let Ok(mut guard) = state.lock() {
            if !info.is_null() {
                let info = unsafe { &*info };
                if !info.default_source_name.is_null() {
                    guard.default_source = Some(
                        unsafe { CStr::from_ptr(info.default_source_name) }
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                if !info.default_sink_name.is_null() {
                    guard.default_sink = Some(
                        unsafe { CStr::from_ptr(info.default_sink_name) }
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
            guard.done = true;
        }
    }

    unsafe extern "C" fn source_info_cb(
        _ctx: *mut c_void,
        info: *const PaDeviceInfoPrefix,
        eol: c_int,
        userdata: *mut c_void,
    ) {
        let state = unsafe { &*(userdata as *const Mutex<EnumState>) };
        if let Ok(mut guard) = state.lock() {
            if eol != 0 || info.is_null() {
                guard.done = true;
                return;
            }
            let info = unsafe { &*info };
            if !info.name.is_null() {
                let id = unsafe { CStr::from_ptr(info.name) }
                    .to_string_lossy()
                    .into_owned();
                let desc = if !info.description.is_null() {
                    unsafe { CStr::from_ptr(info.description) }
                        .to_string_lossy()
                        .into_owned()
                } else {
                    id.clone()
                };
                let is_monitor = id.ends_with(".monitor");
                guard.inputs.push((id, desc, is_monitor));
            }
        }
    }

    unsafe extern "C" fn sink_info_cb(
        _ctx: *mut c_void,
        info: *const PaDeviceInfoPrefix,
        eol: c_int,
        userdata: *mut c_void,
    ) {
        let state = unsafe { &*(userdata as *const Mutex<EnumState>) };
        if let Ok(mut guard) = state.lock() {
            if eol != 0 || info.is_null() {
                guard.done = true;
                return;
            }
            let info = unsafe { &*info };
            if !info.name.is_null() {
                let id = unsafe { CStr::from_ptr(info.name) }
                    .to_string_lossy()
                    .into_owned();
                let desc = if !info.description.is_null() {
                    unsafe { CStr::from_ptr(info.description) }
                        .to_string_lossy()
                        .into_owned()
                } else {
                    id.clone()
                };
                guard.outputs.push((id, desc));
            }
        }
    }

    pub fn list_devices() -> Result<AudioDevices> {
        // Ensure libpulse-simple is reachable too
        let _ = simple_api()?;
        unsafe {
            let lib = Library::new("libpulse.so.0")
                .or_else(|_| Library::new("libpulse.so"))
                .map_err(|_| Error::message("error.audio_unavailable"))?;

            let ml_new = *lib
                .get::<unsafe extern "C" fn() -> *mut c_void>(b"pa_threaded_mainloop_new\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ml_api = *lib
                .get::<unsafe extern "C" fn(*mut c_void) -> *mut c_void>(
                    b"pa_threaded_mainloop_get_api\0",
                )
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ml_start = *lib
                .get::<unsafe extern "C" fn(*mut c_void) -> c_int>(b"pa_threaded_mainloop_start\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ml_stop = *lib
                .get::<unsafe extern "C" fn(*mut c_void)>(b"pa_threaded_mainloop_stop\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ml_lock = *lib
                .get::<unsafe extern "C" fn(*mut c_void)>(b"pa_threaded_mainloop_lock\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ml_unlock = *lib
                .get::<unsafe extern "C" fn(*mut c_void)>(b"pa_threaded_mainloop_unlock\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ml_free = *lib
                .get::<unsafe extern "C" fn(*mut c_void)>(b"pa_threaded_mainloop_free\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ctx_new = *lib
                .get::<unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void>(
                    b"pa_context_new\0",
                )
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ctx_connect = *lib
                .get::<unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *const c_void) -> c_int>(
                    b"pa_context_connect\0",
                )
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ctx_state = *lib
                .get::<unsafe extern "C" fn(*mut c_void) -> c_int>(b"pa_context_get_state\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ctx_disconnect = *lib
                .get::<unsafe extern "C" fn(*mut c_void)>(b"pa_context_disconnect\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let ctx_unref = *lib
                .get::<unsafe extern "C" fn(*mut c_void)>(b"pa_context_unref\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let op_unref = *lib
                .get::<unsafe extern "C" fn(*mut c_void)>(b"pa_operation_unref\0")
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let get_server = *lib
                .get::<unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn(*mut c_void, *const PaServerInfoPrefix, *mut c_void), *mut c_void) -> *mut c_void>(
                    b"pa_context_get_server_info\0",
                )
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let get_sources = *lib
                .get::<unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn(*mut c_void, *const PaDeviceInfoPrefix, c_int, *mut c_void), *mut c_void) -> *mut c_void>(
                    b"pa_context_get_source_info_list\0",
                )
                .map_err(|_| Error::message("error.audio_unavailable"))?;
            let get_sinks = *lib
                .get::<unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn(*mut c_void, *const PaDeviceInfoPrefix, c_int, *mut c_void), *mut c_void) -> *mut c_void>(
                    b"pa_context_get_sink_info_list\0",
                )
                .map_err(|_| Error::message("error.audio_unavailable"))?;

            let ml = ml_new();
            if ml.is_null() {
                return Err(Error::message("error.audio_unavailable"));
            }
            let api = ml_api(ml);
            let app_name = CString::new("Velt").unwrap();
            let ctx = ctx_new(api, app_name.as_ptr());
            if ctx.is_null() {
                ml_free(ml);
                return Err(Error::message("error.audio_unavailable"));
            }
            ml_lock(ml);
            if ml_start(ml) != 0 || ctx_connect(ctx, ptr::null(), 0, ptr::null()) != 0 {
                ctx_unref(ctx);
                ml_unlock(ml);
                ml_stop(ml);
                ml_free(ml);
                return Err(Error::message("error.audio_unavailable"));
            }
            ml_unlock(ml);

            let deadline = Instant::now() + Duration::from_secs(2);
            let mut ready = false;
            while Instant::now() < deadline {
                ml_lock(ml);
                let st = ctx_state(ctx);
                ml_unlock(ml);
                if st == PA_CONTEXT_READY {
                    ready = true;
                    break;
                }
                if st == PA_CONTEXT_FAILED || st == PA_CONTEXT_TERMINATED {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }

            let state = Box::new(Mutex::new(EnumState {
                done: false,
                default_source: None,
                default_sink: None,
                inputs: Vec::new(),
                outputs: Vec::new(),
            }));
            let state_ptr = (&*state as *const Mutex<EnumState>) as *mut c_void;

            if ready {
                let wait_op = |op: *mut c_void, state: &Mutex<EnumState>| {
                    if op.is_null() {
                        return;
                    }
                    let op_deadline = Instant::now() + Duration::from_secs(2);
                    while Instant::now() < op_deadline {
                        if state.lock().map(|g| g.done).unwrap_or(true) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    ml_lock(ml);
                    op_unref(op);
                    ml_unlock(ml);
                };

                ml_lock(ml);
                let op = get_server(ctx, server_info_cb, state_ptr);
                ml_unlock(ml);
                wait_op(op, &state);

                if let Ok(mut g) = state.lock() {
                    g.done = false;
                }
                ml_lock(ml);
                let op = get_sources(ctx, source_info_cb, state_ptr);
                ml_unlock(ml);
                wait_op(op, &state);

                if let Ok(mut g) = state.lock() {
                    g.done = false;
                }
                ml_lock(ml);
                let op = get_sinks(ctx, sink_info_cb, state_ptr);
                ml_unlock(ml);
                wait_op(op, &state);
            }

            ml_lock(ml);
            ctx_disconnect(ctx);
            ctx_unref(ctx);
            ml_unlock(ml);
            ml_stop(ml);
            ml_free(ml);

            if !ready {
                return Err(Error::message("error.audio_unavailable"));
            }

            let guard = state.lock().unwrap();
            let has_non_monitor = guard.inputs.iter().any(|(_, _, mon)| !*mon);
            let inputs = guard
                .inputs
                .iter()
                .filter(|(_, _, mon)| !has_non_monitor || !*mon)
                .map(|(id, name, _)| AudioDeviceInfo {
                    is_default: guard.default_source.as_deref() == Some(id.as_str()),
                    id: id.clone(),
                    name: name.clone(),
                })
                .collect();
            let outputs = guard
                .outputs
                .iter()
                .map(|(id, name)| AudioDeviceInfo {
                    is_default: guard.default_sink.as_deref() == Some(id.as_str()),
                    id: id.clone(),
                    name: name.clone(),
                })
                .collect();
            Ok(AudioDevices {
                inputs,
                outputs,
                permission_denied: false,
            })
        }
    }

    pub struct CaptureStream {
        api: &'static PulseSimpleApi,
        handle: *mut c_void,
    }

    unsafe impl Send for CaptureStream {}

    impl CaptureStream {
        pub fn open(device_id: Option<&str>) -> Result<Self> {
            let api = simple_api()?;
            let app = CString::new("Velt").unwrap();
            let stream = CString::new("Microphone").unwrap();
            let dev = device_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|s| CString::new(s).ok());
            let ss = PaSampleSpec {
                format: PA_SAMPLE_S16LE,
                rate: CAPTURE_SAMPLE_RATE,
                channels: 1,
            };
            // 16 ms fragments @ 16 kHz mono i16 = 512 bytes
            let attr = PaBufferAttr {
                maxlength: c_uint::MAX,
                tlength: c_uint::MAX,
                prebuf: c_uint::MAX,
                minreq: c_uint::MAX,
                fragsize: 512,
            };
            let mut err: c_int = 0;
            let handle = unsafe {
                (api.new)(
                    ptr::null(),
                    app.as_ptr(),
                    PA_STREAM_RECORD,
                    dev.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
                    stream.as_ptr(),
                    &ss,
                    ptr::null(),
                    &attr,
                    &mut err,
                )
            };
            if handle.is_null() {
                return Err(Error::message("error.audio_device"));
            }
            Ok(Self { api, handle })
        }

        pub fn read(&mut self, buf: &mut [i16]) -> Result<()> {
            let mut err: c_int = 0;
            let bytes = buf.len() * 2;
            let rc = unsafe { (self.api.read)(self.handle, buf.as_mut_ptr().cast(), bytes, &mut err) };
            if rc < 0 {
                return Err(Error::message("error.audio_device"));
            }
            Ok(())
        }
    }

    impl Drop for CaptureStream {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe { (self.api.free)(self.handle) };
                self.handle = ptr::null_mut();
            }
        }
    }

    pub struct PlaybackStream {
        api: &'static PulseSimpleApi,
        handle: *mut c_void,
    }

    unsafe impl Send for PlaybackStream {}

    impl PlaybackStream {
        pub fn open(device_id: Option<&str>) -> Result<Self> {
            let api = simple_api()?;
            let app = CString::new("Velt").unwrap();
            let stream = CString::new("Voice").unwrap();
            let dev = device_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|s| CString::new(s).ok());
            let ss = PaSampleSpec {
                format: PA_SAMPLE_S16LE,
                rate: PLAYBACK_SAMPLE_RATE,
                channels: 1,
            };
            // ~40 ms target playback buffer @ 24 kHz mono i16 = 1920 bytes
            let attr = PaBufferAttr {
                maxlength: c_uint::MAX,
                tlength: 1920,
                prebuf: 960,
                minreq: 480,
                fragsize: c_uint::MAX,
            };
            let mut err: c_int = 0;
            let handle = unsafe {
                (api.new)(
                    ptr::null(),
                    app.as_ptr(),
                    PA_STREAM_PLAYBACK,
                    dev.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
                    stream.as_ptr(),
                    &ss,
                    ptr::null(),
                    &attr,
                    &mut err,
                )
            };
            if handle.is_null() {
                return Err(Error::message("error.audio_device"));
            }
            Ok(Self { api, handle })
        }

        pub fn write(&mut self, samples: &[i16]) -> Result<()> {
            if samples.is_empty() {
                return Ok(());
            }
            let mut err: c_int = 0;
            let rc = unsafe {
                (self.api.write)(
                    self.handle,
                    samples.as_ptr().cast(),
                    samples.len() * 2,
                    &mut err,
                )
            };
            if rc < 0 {
                return Err(Error::message("error.audio_device"));
            }
            Ok(())
        }

        pub fn flush(&mut self) {
            let mut err: c_int = 0;
            unsafe {
                let _ = (self.api.flush)(self.handle, &mut err);
            }
        }

        pub fn drain(&mut self) {
            let mut err: c_int = 0;
            unsafe {
                let _ = (self.api.drain)(self.handle, &mut err);
            }
        }
    }

    impl Drop for PlaybackStream {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe { (self.api.free)(self.handle) };
                self.handle = ptr::null_mut();
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use ringbuf::{
        HeapRb,
        traits::{Consumer, Observer, Producer, Split},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::Duration;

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

    pub struct CaptureStream {
        _stream: cpal::Stream,
        consumer: ringbuf::HeapCons<i16>,
        failed: Arc<AtomicBool>,
    }

    // SAFETY: CaptureStream is moved once into its dedicated audio capture thread.
    unsafe impl Send for CaptureStream {}

    impl CaptureStream {
        pub fn open(device_id: Option<&str>) -> Result<Self> {
            let host = cpal::default_host();
            let device = device_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|target| {
                    host.input_devices()
                        .ok()
                        .and_then(|mut it| it.find(|d| device_name(d) == target))
                })
                .or_else(|| host.default_input_device())
                .ok_or_else(|| Error::message("error.mic_missing"))?;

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
                    &config,
                    move |data: &[f32], _| {
                        let frames = data.len() / channels.max(1);
                        while (phase as usize) < frames {
                            let idx = phase as usize;
                            let mut mono = 0.0f32;
                            for c in 0..channels.max(1) {
                                mono += data[idx * channels.max(1) + c];
                            }
                            mono /= channels.max(1) as f32;
                            let sample = (mono.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                            let _ = producer.try_push(sample);
                            phase += ratio;
                        }
                        phase -= frames as f64;
                    },
                    move |_| {
                        err_flag.store(true, Ordering::Relaxed);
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
            stream.play().map_err(|_| Error::message("error.audio_device"))?;
            Ok(Self {
                _stream: stream,
                consumer,
                failed,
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
                    std::thread::sleep(Duration::from_millis(4));
                }
            }
            Ok(())
        }
    }

    pub struct PlaybackStream {
        _stream: cpal::Stream,
        producer: ringbuf::HeapProd<i16>,
        clear_flag: Arc<AtomicBool>,
        failed: Arc<AtomicBool>,
    }

    unsafe impl Send for PlaybackStream {}

    impl PlaybackStream {
        pub fn open(device_id: Option<&str>) -> Result<Self> {
            let host = cpal::default_host();
            let device = device_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|target| {
                    host.output_devices()
                        .ok()
                        .and_then(|mut it| it.find(|d| device_name(d) == target))
                })
                .or_else(|| host.default_output_device())
                .ok_or_else(|| Error::message("error.audio_device"))?;

            let supported = device
                .default_output_config()
                .map_err(|_| Error::message("error.audio_device"))?;
            let out_rate = supported.sample_rate() as f64;
            let channels = supported.channels() as usize;
            let config: cpal::StreamConfig = supported.into();

            let rb = HeapRb::<i16>::new(PLAYBACK_SAMPLE_RATE as usize * 4);
            let (producer, mut consumer) = rb.split();
            let clear_flag = Arc::new(AtomicBool::new(false));
            let clear_cb = clear_flag.clone();
            let failed = Arc::new(AtomicBool::new(false));
            let err_flag = failed.clone();

            let step = PLAYBACK_SAMPLE_RATE as f64 / out_rate;
            let mut frac = 0.0f64;
            let mut curr = 0.0f32;
            let mut next = 0.0f32;

            let stream = device
                .build_output_stream(
                    &config,
                    move |data: &mut [f32], _| {
                        if clear_cb.swap(false, Ordering::AcqRel) {
                            while consumer.try_pop().is_some() {}
                            curr = 0.0;
                            next = 0.0;
                        }
                        for frame in data.chunks_mut(channels.max(1)) {
                            frac += step;
                            while frac >= 1.0 {
                                frac -= 1.0;
                                curr = next;
                                next = consumer
                                    .try_pop()
                                    .map(|s| s as f32 / 32768.0)
                                    .unwrap_or(0.0);
                            }
                            let val = curr + (next - curr) * frac as f32;
                            for slot in frame.iter_mut() {
                                *slot = val;
                            }
                        }
                    },
                    move |_| {
                        err_flag.store(true, Ordering::Relaxed);
                    },
                    None,
                )
                .map_err(|_| Error::message("error.audio_device"))?;
            stream.play().map_err(|_| Error::message("error.audio_device"))?;
            Ok(Self {
                _stream: stream,
                producer,
                clear_flag,
                failed,
            })
        }

        pub fn write(&mut self, samples: &[i16]) -> Result<()> {
            let mut off = 0;
            while off < samples.len() {
                if self.failed.load(Ordering::Relaxed) {
                    return Err(Error::message("error.audio_device"));
                }
                let pushed = self.producer.push_slice(&samples[off..]);
                off += pushed;
                if off < samples.len() {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            Ok(())
        }

        pub fn flush(&mut self) {
            self.clear_flag.store(true, Ordering::Release);
        }

        pub fn drain(&mut self) {
            let deadline = std::time::Instant::now() + Duration::from_secs(4);
            while !self.producer.is_empty() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

pub use platform::{CaptureStream, PlaybackStream, list_devices};
