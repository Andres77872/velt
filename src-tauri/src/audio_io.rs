use velt_core::{
    Error, Result,
    audio::{AudioDeviceInfo, AudioDevices, CAPTURE_SAMPLE_RATE, PLAYBACK_SAMPLE_RATE},
};

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use libloading::Library;
    use ringbuf::traits::Producer;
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
    type PaSimpleGetLatency = unsafe extern "C" fn(s: *mut c_void, error: *mut c_int) -> u64;
    type PaSimpleFree = unsafe extern "C" fn(s: *mut c_void);

    struct PulseSimpleApi {
        _lib: Library,
        new: PaSimpleNew,
        read: PaSimpleRead,
        write: PaSimpleWrite,
        flush: PaSimpleFlush,
        drain: PaSimpleDrain,
        get_latency: Option<PaSimpleGetLatency>,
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
            let get_latency = lib
                .get::<PaSimpleGetLatency>(b"pa_simple_get_latency\0")
                .ok()
                .map(|sym| *sym);
            let free = *lib.get::<PaSimpleFree>(b"pa_simple_free\0").map_err(|_| ())?;
            Ok(PulseSimpleApi {
                _lib: lib,
                new,
                read,
                write,
                flush,
                drain,
                get_latency,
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
            let mut handle = unsafe {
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
            if handle.is_null() && dev.is_some() {
                // Saved device was unplugged or renamed — fall back to PulseAudio/PipeWire default
                err = 0;
                handle = unsafe {
                    (api.new)(
                        ptr::null(),
                        app.as_ptr(),
                        PA_STREAM_RECORD,
                        ptr::null(),
                        stream.as_ptr(),
                        &ss,
                        ptr::null(),
                        &attr,
                        &mut err,
                    )
                };
            }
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

        pub fn latency_ms(&self) -> u32 {
            if let Some(get_latency) = self.api.get_latency {
                let mut err: c_int = 0;
                let us = unsafe { get_latency(self.handle, &mut err) };
                if err == 0 && us <= 500_000 {
                    return ((us / 1000) as u32).clamp(8, 250);
                }
            }
            16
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
        render_tap: Option<ringbuf::HeapProd<i16>>,
        last_sample: i16,
        failed: bool,
    }

    unsafe impl Send for PlaybackStream {}

    impl PlaybackStream {
        pub fn open(device_id: Option<&str>) -> Result<Self> {
            Self::open_with_render_tap(device_id, None)
        }

        pub fn open_with_render_tap(
            device_id: Option<&str>,
            render_tap: Option<ringbuf::HeapProd<i16>>,
        ) -> Result<Self> {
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
            // ~40 ms target playback buffer @ 24 kHz mono i16 = 1920 bytes; cap maxlength at 80 ms
            let attr = PaBufferAttr {
                maxlength: 3840,
                tlength: 1920,
                prebuf: 480,
                minreq: 480,
                fragsize: c_uint::MAX,
            };
            let mut err: c_int = 0;
            let mut handle = unsafe {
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
            if handle.is_null() && dev.is_some() {
                // Saved output device was unplugged or renamed — fall back to system default
                err = 0;
                handle = unsafe {
                    (api.new)(
                        ptr::null(),
                        app.as_ptr(),
                        PA_STREAM_PLAYBACK,
                        ptr::null(),
                        stream.as_ptr(),
                        &ss,
                        ptr::null(),
                        &attr,
                        &mut err,
                    )
                };
            }
            if handle.is_null() {
                return Err(Error::message("error.audio_device"));
            }
            Ok(Self {
                api,
                handle,
                render_tap,
                last_sample: 0,
                failed: false,
            })
        }

        pub fn write(&mut self, samples: &[i16]) -> Result<()> {
            self.write_until(samples, || false).map(|_| ())
        }

        pub fn write_until(
            &mut self,
            samples: &[i16],
            abort: impl Fn() -> bool,
        ) -> Result<bool> {
            if samples.is_empty() {
                return Ok(true);
            }
            if self.failed {
                return Err(Error::message("error.audio_device"));
            }
            if abort() {
                return Ok(false);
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
                self.failed = true;
                return Err(Error::message("error.audio_device"));
            }
            self.last_sample = *samples.last().unwrap_or(&0);
            if let Some(ref mut prod) = self.render_tap {
                let _ = prod.push_slice(samples);
            }
            Ok(true)
        }

        pub fn flush(&mut self) {
            self.last_sample = 0;
            let mut err: c_int = 0;
            unsafe {
                let _ = (self.api.flush)(self.handle, &mut err);
            }
        }

        pub fn flush_with_fade(&mut self) {
            let start = self.last_sample;
            self.flush();
            if !self.failed && start.abs() > 32 {
                // 240 samples (480 bytes == prebuf): 5 ms linear decay to zero + 5 ms silence
                let mut tail = [0i16; 240];
                let ramp = 120usize;
                for (i, slot) in tail[..ramp].iter_mut().enumerate() {
                    let fade = 1.0 - (i as f32 / ramp as f32);
                    *slot = (start as f32 * fade).round() as i16;
                }
                let mut err: c_int = 0;
                unsafe {
                    let _ = (self.api.write)(
                        self.handle,
                        tail.as_ptr().cast(),
                        tail.len() * 2,
                        &mut err,
                    );
                }
            }
        }

        pub fn set_paused(&mut self, _paused: bool) {}

        pub fn drain(&mut self) {
            let _ = self.drain_until(|| false);
        }

        pub fn drain_until(&mut self, abort: impl Fn() -> bool) -> Result<bool> {
            if self.failed {
                return Err(Error::message("error.audio_device"));
            }
            if abort() {
                self.flush_with_fade();
                return Ok(false);
            }
            if let Some(get_latency) = self.api.get_latency {
                let deadline = Instant::now() + Duration::from_millis(500);
                while Instant::now() < deadline {
                    if abort() {
                        self.flush_with_fade();
                        return Ok(false);
                    }
                    let mut err: c_int = 0;
                    let us = unsafe { get_latency(self.handle, &mut err) };
                    if err != 0 || us <= 15_000 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            if abort() {
                self.flush_with_fade();
                return Ok(false);
            }
            let mut err: c_int = 0;
            let rc = unsafe { (self.api.drain)(self.handle, &mut err) };
            if rc < 0 {
                self.failed = true;
                return Err(Error::message("error.audio_device"));
            }
            self.last_sample = 0;
            Ok(true)
        }

        pub fn latency_ms(&self) -> u32 {
            if let Some(get_latency) = self.api.get_latency {
                let mut err: c_int = 0;
                let us = unsafe { get_latency(self.handle, &mut err) };
                if err == 0 && us <= 500_000 {
                    return ((us / 1000) as u32).clamp(10, 250);
                }
            }
            40
        }

        pub fn has_failed(&self) -> bool {
            self.failed
        }

        pub const fn render_tap_backlog_limits() -> (usize, usize) {
            // Linux taps pre-buffer alongside pa_simple_write (maxlength = 80 ms, tlength = 40 ms),
            // so allow the initial burst prefill without truncating early speech reference.
            let max = (PLAYBACK_SAMPLE_RATE as usize * 120) / 1000; // 120 ms
            let target = (PLAYBACK_SAMPLE_RATE as usize * 40) / 1000; // 40 ms
            (max, target)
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

#[cfg(any(target_os = "macos", test))]
fn step_linear_fade(fade_start: f32, fade_remaining: &mut usize, fade_total: usize) -> f32 {
    if *fade_remaining == 0 || fade_total == 0 {
        return 0.0;
    }
    *fade_remaining -= 1;
    fade_start * (*fade_remaining as f32 / fade_total as f32)
}

#[cfg(any(target_os = "macos", test))]
const MACOS_RENDER_TAP_TAIL_SAMPLES: usize = 240; // 10 ms @ 24 kHz

#[cfg(any(target_os = "macos", test))]
struct MacRenderTapGate {
    active: bool,
    tail_samples: usize,
    tap_frac: f64,
}

#[cfg(any(target_os = "macos", test))]
impl MacRenderTapGate {
    const fn new() -> Self {
        Self {
            active: false,
            tail_samples: 0,
            tap_frac: 0.0,
        }
    }

    fn reset(&mut self) {
        self.active = false;
        self.tail_samples = 0;
        self.tap_frac = 0.0;
    }

    fn step<F: FnMut(i16)>(&mut self, rendering_audio: bool, val: f32, step: f64, mut emit: F) {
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
    use std::time::{Duration, Instant};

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
            cpal::ErrorKind::DeviceChanged
                | cpal::ErrorKind::Xrun
                | cpal::ErrorKind::RealtimeDenied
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
            stream.play().map_err(|_| Error::message("error.audio_device"))?;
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
            render_tap: Option<ringbuf::HeapProd<i16>>,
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
            let (device, supported) = match requested
                .and_then(|d| d.default_output_config().ok().map(|cfg| (d, cfg)))
            {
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
            let mut tap_gate = MacRenderTapGate::new();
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
            stream.play().map_err(|_| Error::message("error.audio_device"))?;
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

        pub fn write_until(
            &mut self,
            samples: &[i16],
            abort: impl Fn() -> bool,
        ) -> Result<bool> {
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
}

pub use platform::{CaptureStream, PlaybackStream, list_devices};

#[cfg(test)]
mod common_tests {
    use super::*;

    #[test]
    fn linear_fade_ramps_smoothly_to_zero_without_step_clicks() {
        let total = 288usize; // 6 ms @ 48 kHz
        let mut remaining = total;
        let start = 0.8f32;
        let mut prev = start;
        let max_step = start / total as f32 + 1e-5;
        for _ in 0..total {
            let val = step_linear_fade(start, &mut remaining, total);
            assert!(val <= prev);
            assert!((prev - val) <= max_step);
            prev = val;
        }
        assert_eq!(remaining, 0);
        assert_eq!(prev, 0.0);
        assert_eq!(step_linear_fade(start, &mut remaining, total), 0.0);
    }

    #[test]
    fn macos_render_tap_omits_idle_silence_and_flushes_short_tail() {
        let mut gate = MacRenderTapGate::new();
        let step = PLAYBACK_SAMPLE_RATE as f64 / 48_000.0; // 0.5 (48 kHz -> 24 kHz)
        let mut tapped = Vec::<i16>::new();

        // 500 ms of idle silence before TTS starts must push ZERO samples
        for _ in 0..24_000 {
            gate.step(false, 0.0, step, |s| tapped.push(s));
        }
        assert!(tapped.is_empty());

        // 40 ms of active audio @ 48 kHz = 1,920 frames -> 960 samples @ 24 kHz
        for _ in 0..1_920 {
            gate.step(true, 0.5, step, |s| tapped.push(s));
        }
        assert_eq!(tapped.len(), 960);
        assert!(tapped.iter().all(|&s| s > 15_000));

        // Returning to silence flushes exactly MACOS_RENDER_TAP_TAIL_SAMPLES (10 ms) and stops
        tapped.clear();
        for _ in 0..24_000 {
            gate.step(false, 0.0, step, |s| tapped.push(s));
        }
        assert_eq!(tapped.len(), MACOS_RENDER_TAP_TAIL_SAMPLES);
        assert!(tapped.iter().all(|&s| s == 0));

        // Reset clears active tail cleanly
        gate.step(true, 0.5, step, |_| {});
        gate.reset();
        tapped.clear();
        for _ in 0..1_000 {
            gate.step(false, 0.0, step, |s| tapped.push(s));
        }
        assert!(tapped.is_empty());
    }

    #[test]
    fn platform_render_tap_backlog_limits_stay_causal() {
        let (max_samples, target_samples) = PlaybackStream::render_tap_backlog_limits();
        assert!(target_samples >= 240); // >= 10 ms (1 RENDER_APM_FRAME)
        assert!(max_samples > target_samples);
        #[cfg(target_os = "macos")]
        {
            assert_eq!(max_samples, 960); // 40 ms
            assert_eq!(target_samples, 240); // 10 ms
        }
        #[cfg(target_os = "linux")]
        {
            assert_eq!(max_samples, 2_880); // 120 ms (preserves 80 ms PA burst prefill)
            assert_eq!(target_samples, 960); // 40 ms
        }
    }
}
