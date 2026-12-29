#[cfg(target_os = "linux")]
mod clipboard;
#[cfg(target_os = "macos")]
mod pasteboard;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(feature = "spike")]
pub mod spike;
#[cfg(target_os = "windows")]
mod win_clipboard;

#[cfg(target_os = "linux")]
pub use clipboard::{read_clipboard_image, read_clipboard_text};

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub enum ClipboardImage {
    Encoded(Vec<u8>),
    File(std::path::PathBuf),
}

#[cfg(target_os = "windows")]
pub async fn read_clipboard_image(_app: &AppHandle) -> Option<ClipboardImage> {
    tauri::async_runtime::spawn_blocking(win_clipboard::read_clipboard_image)
        .await
        .ok()
        .flatten()
}

use serde::Serialize;
use std::{
    str::FromStr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, DragDropEvent, Emitter, Listener, Manager, PhysicalPosition, PhysicalSize,
    WebviewWindow,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use velt_core::locale::Message;

#[derive(Clone, Serialize)]
pub struct ShortcutStatus {
    pub requested: String,
    pub effective: Option<String>,
    pub detail: Message,
}

#[derive(Clone, Serialize)]
pub struct Shortcuts {
    #[serde(flatten)]
    pub quick: ShortcutStatus,
    pub call: ShortcutStatus,
}

#[derive(Clone)]
pub struct Bindings {
    pub quick: String,
    pub call: String,
}

impl Bindings {
    pub fn new(quick: String, call: String) -> Self {
        Self { quick, call }
    }

    fn waiting(&self, detail: &'static str) -> Shortcuts {
        Shortcuts {
            quick: ShortcutStatus::new(&self.quick, None, detail),
            call: ShortcutStatus::new(&self.call, None, detail),
        }
    }

    fn call_available(&self) -> bool {
        !self.call.is_empty()
            && Shortcut::from_str(&self.call).is_ok_and(|key| {
                !key.mods.is_empty() && Some(key) != Shortcut::from_str(&self.quick).ok()
            })
    }
}

impl ShortcutStatus {
    fn new(requested: &str, effective: Option<String>, detail: &'static str) -> Self {
        let key = if requested.is_empty() {
            "shortcut.disabled"
        } else {
            detail
        };
        Self {
            requested: requested.to_owned(),
            effective,
            detail: Message::new(key),
        }
    }
}

#[derive(Default)]
struct NativeBindings {
    quick: Option<Shortcut>,
    call: Option<Shortcut>,
}

/// What the clipboard offers, from its type list alone. `change` is a counter that moves when
/// the clipboard changes; it is only comparable with earlier values from the same run.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct ClipboardProbe {
    pub image: bool,
    pub text: bool,
    pub change: u64,
}

pub async fn clipboard_probe(app: &AppHandle) -> ClipboardProbe {
    #[cfg(target_os = "linux")]
    {
        clipboard::probe(app).await
    }
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        tauri::async_runtime::spawn_blocking(pasteboard::probe)
            .await
            .unwrap_or_default()
    }
    #[cfg(target_os = "windows")]
    {
        let _ = app;
        tauri::async_runtime::spawn_blocking(win_clipboard::probe)
            .await
            .unwrap_or_default()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = app;
        ClipboardProbe::default()
    }
}

pub struct Desktop {
    status: Mutex<Shortcuts>,
    native: Mutex<NativeBindings>,
    pub(crate) initial_call: AtomicBool,
    #[cfg(target_os = "linux")]
    portal: Mutex<Option<tokio::sync::watch::Sender<Bindings>>>,
    always_on_top: AtomicBool,
    is_focused: AtomicBool,
    last_blur: Mutex<Option<Instant>>,
    last_revealed: Mutex<Option<Instant>>,
    native_dialog_depth: AtomicUsize,
    last_dialog_closed: Mutex<Option<Instant>>,
    drag_drop_active: AtomicBool,
    last_drag_drop_ended: Mutex<Option<Instant>>,
    last_window_pos: Mutex<Option<PhysicalPosition<i32>>>,
    last_window_size: Mutex<Option<PhysicalSize<u32>>>,
    last_window_transform: Mutex<Option<Instant>>,
    focus_epoch: AtomicU64,
}

impl Desktop {
    pub fn new(keys: &Bindings, always_on_top: bool, initial_call: bool) -> Self {
        Self {
            status: Mutex::new(keys.waiting("shortcut.binding")),
            native: Mutex::new(NativeBindings::default()),
            initial_call: AtomicBool::new(initial_call),
            #[cfg(target_os = "linux")]
            portal: Mutex::new(None),
            always_on_top: AtomicBool::new(always_on_top),
            is_focused: AtomicBool::new(false),
            last_blur: Mutex::new(None),
            last_revealed: Mutex::new(None),
            native_dialog_depth: AtomicUsize::new(0),
            last_dialog_closed: Mutex::new(None),
            drag_drop_active: AtomicBool::new(false),
            last_drag_drop_ended: Mutex::new(None),
            last_window_pos: Mutex::new(None),
            last_window_size: Mutex::new(None),
            last_window_transform: Mutex::new(None),
            focus_epoch: AtomicU64::new(0),
        }
    }

    fn was_focused_recently(&self, tolerance: Duration) -> bool {
        if self.is_focused.load(Ordering::SeqCst) {
            return true;
        }
        self.last_blur
            .lock()
            .unwrap()
            .is_some_and(|at| at.elapsed() <= tolerance)
    }
}

pub struct NativeDialogGuard {
    app: AppHandle,
}

impl Drop for NativeDialogGuard {
    fn drop(&mut self) {
        let desktop = self.app.state::<Desktop>();
        desktop.native_dialog_depth.fetch_sub(1, Ordering::SeqCst);
        *desktop.last_dialog_closed.lock().unwrap() = Some(Instant::now());
    }
}

/// Suppresses blur auto-hide while an OS file picker is open and briefly after it closes.
pub fn enter_native_dialog(app: &AppHandle) -> NativeDialogGuard {
    let desktop = app.state::<Desktop>();
    desktop.native_dialog_depth.fetch_add(1, Ordering::SeqCst);
    desktop.focus_epoch.fetch_add(1, Ordering::SeqCst);
    NativeDialogGuard { app: app.clone() }
}

pub fn set_always_on_top(app: &AppHandle, enabled: bool) {
    let desktop = app.state::<Desktop>();
    desktop.always_on_top.store(enabled, Ordering::SeqCst);
    if enabled {
        desktop.focus_epoch.fetch_add(1, Ordering::SeqCst);
    }
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window("main") {
            let _ = window.set_always_on_top(enabled);
        }
    });
}

pub fn status(app: &AppHandle) -> Shortcuts {
    app.state::<Desktop>().status.lock().unwrap().clone()
}

fn update(app: &AppHandle, next: Shortcuts) {
    let state = app.state::<Desktop>();
    let mut status = state.status.lock().unwrap();
    if status.quick.requested != next.quick.requested
        || status.call.requested != next.call.requested
    {
        return;
    }
    *status = next;
    let _ = app.emit("shortcut-status", status.clone());
}

pub fn is_wayland() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "wayland")
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    if !is_wayland() {
        app.plugin(tauri_plugin_global_shortcut::Builder::new().build())?;
    }
    Ok(())
}

pub fn bind(app: &AppHandle, requested: Bindings) {
    let desktop = app.state::<Desktop>();
    *desktop.status.lock().unwrap() = requested.waiting("shortcut.binding");
    #[cfg(target_os = "linux")]
    if is_wayland() {
        update(app, requested.waiting("shortcut.portal_wait"));
        let mut portal = desktop.portal.lock().unwrap();
        if let Some(sender) = &*portal {
            sender.send_replace(requested);
        } else {
            let (sender, receiver) = tokio::sync::watch::channel(requested);
            *portal = Some(sender);
            tauri::async_runtime::spawn(portal::portal_loop(app.clone(), receiver));
        }
        return;
    }
    // Global shortcut registration dispatches to the main thread itself.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let desktop = app.state::<Desktop>();
        let mut current = desktop.native.lock().unwrap();
        let latest = status(&app);
        if latest.quick.requested != requested.quick || latest.call.requested != requested.call {
            return;
        }
        // Release an old mic binding before giving that chord to the text launcher.
        if let Some(old) = current.call
            && (!requested.call_available() || Some(old) != requested.call.parse().ok())
        {
            let _ = app.global_shortcut().unregister(old);
            current.call = None;
        }
        let quick = bind_native(&app, &requested.quick, &mut current.quick, Opening::Quick);
        let call = if requested.call_available() && current.quick != requested.call.parse().ok() {
            bind_native(&app, &requested.call, &mut current.call, Opening::Call)
        } else {
            ShortcutStatus::new(&requested.call, None, "shortcut.conflict")
        };
        update(&app, Shortcuts { quick, call });
    });
}

fn bind_native(
    app: &AppHandle,
    requested: &str,
    current: &mut Option<Shortcut>,
    opening: Opening,
) -> ShortcutStatus {
    let Ok(parsed) = Shortcut::from_str(requested) else {
        return ShortcutStatus::new(requested, None, "shortcut.invalid");
    };
    if *current != Some(parsed) {
        let registered = app
            .global_shortcut()
            .on_shortcut(parsed, move |app, key, event| {
                if event.state() != ShortcutState::Pressed {
                    return;
                }
                if opening == Opening::Call {
                    // A stale callback after a rebind must never open a microphone.
                    if status(app)
                        .call
                        .effective
                        .as_deref()
                        .and_then(|s| s.parse().ok())
                        == Some(*key)
                    {
                        reveal(app, None, Opening::Call);
                    }
                } else {
                    toggle_quick(app, None);
                }
            });
        if registered.is_err() {
            return ShortcutStatus::new(
                requested,
                current.map(|key| key.into_string()),
                "shortcut.conflict",
            );
        }
        if let Some(previous) = current.replace(parsed) {
            let _ = app.global_shortcut().unregister(previous);
        }
    }
    ShortcutStatus::new(requested, Some(requested.to_owned()), "shortcut.system")
}

/// What a reveal opens. The global shortcut asks for the quick input, which is the one-row
/// launcher while the session is empty. Opening the app itself (the tray, a launch) asks for the
/// full panel. `Focus` brings an already-visible window forward without reshaping it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    Quick,
    Call,
    Panel,
    Focus,
}

impl Opening {
    /// `velt --show` is what a desktop keyboard shortcut runs where Velt cannot register its own,
    /// so it stands in for quick entry. `--call` starts or focuses a voice call.
    pub fn from_launch_args(args: &[String]) -> Self {
        if args.iter().skip(1).any(|arg| arg == "--call") {
            Self::Call
        } else if args.iter().skip(1).any(|arg| arg == "--show") {
            Self::Quick
        } else {
            Self::Panel
        }
    }
}

/// How long a hidden window waits for the page to put it back into its panel shape before it is
/// shown anyway. The page answers within a few milliseconds; one that is still loading never does.
const PANEL_READY_TIMEOUT: Duration = Duration::from_millis(50);
/// Debounce before auto-hiding after focus loss so transient WM focus bounces settle.
const BLUR_HIDE_DELAY: Duration = Duration::from_millis(160);
/// Minimum grace window after revealing so WM activation handovers never bounce the window shut.
const REVEAL_BLUR_GRACE: Duration = Duration::from_millis(250);
/// Grace window after closing a native OS file dialog while focus returns to Velt.
const DIALOG_BLUR_GRACE: Duration = Duration::from_millis(400);
/// Grace window after an OS file drag-and-drop ends (drop or leave) while focus settles.
const DRAG_DROP_BLUR_GRACE: Duration = Duration::from_millis(400);
/// Grace window after visible window move/resize activity (interactive WM drags/resizes).
const WINDOW_TRANSFORM_BLUR_GRACE: Duration = Duration::from_millis(400);
/// X11 global hotkey grabs briefly emit `FocusOut` (`NotifyGrab`) just before `Pressed` fires;
/// treating a blur this fresh as still-focused ensures the shortcut reliably hides the active panel.
const GRAB_BLUR_TOLERANCE: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QuickToggleAction {
    Hide,
    Focus,
    RevealQuick,
}

fn quick_toggle_action(visible: bool, focused: bool, recently_focused: bool) -> QuickToggleAction {
    if !visible {
        QuickToggleAction::RevealQuick
    } else if focused || recently_focused {
        QuickToggleAction::Hide
    } else {
        QuickToggleAction::Focus
    }
}

fn within_grace(at: Option<Instant>, grace: Duration, now: Instant) -> bool {
    at.is_some_and(|at| now.saturating_duration_since(at) < grace)
}

fn blur_hide_grace_active(
    now: Instant,
    last_dialog_closed: Option<Instant>,
    last_drag_drop_ended: Option<Instant>,
    last_window_transform: Option<Instant>,
) -> bool {
    within_grace(last_dialog_closed, DIALOG_BLUR_GRACE, now)
        || within_grace(last_drag_drop_ended, DRAG_DROP_BLUR_GRACE, now)
        || within_grace(last_window_transform, WINDOW_TRANSFORM_BLUR_GRACE, now)
}

fn blur_hide_wait(
    now: Instant,
    last_revealed: Option<Instant>,
    last_dialog_closed: Option<Instant>,
    last_drag_drop_ended: Option<Instant>,
    last_window_transform: Option<Instant>,
) -> Duration {
    let mut wait = BLUR_HIDE_DELAY;
    for (at, grace) in [
        (last_revealed, REVEAL_BLUR_GRACE),
        (last_dialog_closed, DIALOG_BLUR_GRACE),
        (last_drag_drop_ended, DRAG_DROP_BLUR_GRACE),
        (last_window_transform, WINDOW_TRANSFORM_BLUR_GRACE),
    ] {
        if let Some(at) = at {
            let remaining = grace.saturating_sub(now.saturating_duration_since(at));
            wait = wait.max(remaining);
        }
    }
    wait
}

/// Installs platform-specific window listeners (e.g. GTK `window-state-event` on Linux so
/// compositor activation changes trigger blur-hide even if keyboard focus left earlier during
/// a popup or drag grab).
pub fn attach_window_hooks(app: &AppHandle, window: &WebviewWindow) {
    #[cfg(target_os = "linux")]
    if let Ok(gtk_window) = window.gtk_window() {
        use gtk::prelude::WidgetExt;
        let handle = app.clone();
        gtk_window.connect_window_state_event(move |_, event| {
            if event
                .changed_mask()
                .contains(gtk::gdk::WindowState::FOCUSED)
            {
                let activated = event
                    .new_window_state()
                    .contains(gtk::gdk::WindowState::FOCUSED);
                if activated {
                    on_window_focus_changed(&handle, true);
                } else if handle
                    .get_webview_window("main")
                    .is_some_and(|w| w.is_visible().unwrap_or(false))
                {
                    on_window_focus_changed(&handle, false);
                }
            }
            gtk::glib::Propagation::Proceed
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (app, window);
}

/// True when the window has keyboard focus or (on Linux Wayland/EWMH X11) still holds compositor
/// activation (`GDK_WINDOW_STATE_FOCUSED`), which stays set during interactive WM move/resize
/// grabs, `<select>` popups, and internal GTK DnD grabs while clearing as soon as another app
/// takes focus.
fn is_window_focused(window: &WebviewWindow) -> bool {
    if window.is_focused().unwrap_or(false) {
        return true;
    }
    #[cfg(target_os = "linux")]
    if let Ok(gtk_window) = window.gtk_window() {
        use gtk::prelude::WidgetExt;
        if let Some(gdk_window) = gtk_window.window()
            && gdk_window.state().contains(gtk::gdk::WindowState::FOCUSED)
        {
            return true;
        }
    }
    false
}

/// Stops any active mic (per settings), hides the main window, and notifies the page so popovers
/// close and an empty session pre-shrinks to the launcher shape while hidden.
pub fn hide_webview_window(app: &AppHandle, window: &WebviewWindow) -> tauri::Result<()> {
    app.state::<crate::state::ManagedAudio>()
        .on_panel_hidden(&crate::voice::host(app));
    let desktop = app.state::<Desktop>();
    desktop.initial_call.store(false, Ordering::Release);
    desktop.focus_epoch.fetch_add(1, Ordering::SeqCst);
    desktop.is_focused.store(false, Ordering::SeqCst);
    desktop.drag_drop_active.store(false, Ordering::SeqCst);
    *desktop.last_blur.lock().unwrap() = None;
    *desktop.last_drag_drop_ended.lock().unwrap() = None;
    *desktop.last_window_pos.lock().unwrap() = None;
    *desktop.last_window_size.lock().unwrap() = None;
    *desktop.last_window_transform.lock().unwrap() = None;
    window.hide()?;
    let _ = window.emit("panel-hidden", ());
    Ok(())
}

pub fn hide_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = hide_webview_window(app, &window);
    }
}

/// Global shortcut toggle: opens the quick input when hidden, hides when visible and focused, or
/// brings an unfocused visible window to the front without collapsing an open panel.
pub fn toggle_quick(app: &AppHandle, token: Option<String>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window("main") else {
            return;
        };
        let desktop = handle.state::<Desktop>();
        let visible = window.is_visible().unwrap_or(false);
        let focused = is_window_focused(&window);
        let recently_focused = desktop.was_focused_recently(GRAB_BLUR_TOLERANCE);
        match quick_toggle_action(visible, focused, recently_focused) {
            QuickToggleAction::Hide => {
                let _ = hide_webview_window(&handle, &window);
            }
            QuickToggleAction::Focus => {
                present(&handle, &window, token.as_deref());
                let _ = window.emit("panel-revealed", Opening::Focus);
            }
            QuickToggleAction::RevealQuick => {
                present(&handle, &window, token.as_deref());
                let _ = window.emit("panel-revealed", Opening::Quick);
            }
        }
    });
}

/// Tracks OS file drag-and-drop so focus loss while hovering or dropping never hides the window,
/// and focuses the visible window once files are dropped onto it.
pub fn on_window_drag_drop(app: &AppHandle, event: &DragDropEvent) {
    let desktop = app.state::<Desktop>();
    match event {
        DragDropEvent::Enter { .. } | DragDropEvent::Over { .. } => {
            desktop.drag_drop_active.store(true, Ordering::SeqCst);
            desktop.focus_epoch.fetch_add(1, Ordering::SeqCst);
        }
        DragDropEvent::Drop { .. } => {
            desktop.drag_drop_active.store(false, Ordering::SeqCst);
            *desktop.last_drag_drop_ended.lock().unwrap() = Some(Instant::now());
            desktop.focus_epoch.fetch_add(1, Ordering::SeqCst);
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(window) = handle.get_webview_window("main")
                    && window.is_visible().unwrap_or(false)
                {
                    focus_window(&window);
                }
            });
        }
        DragDropEvent::Leave => {
            desktop.drag_drop_active.store(false, Ordering::SeqCst);
            *desktop.last_drag_drop_ended.lock().unwrap() = Some(Instant::now());
        }
        _ => {}
    }
}

fn record_geometry_change<T: Copy + PartialEq>(slot: &mut Option<T>, next: T) -> bool {
    let changed = slot.is_some_and(|prev| prev != next);
    *slot = Some(next);
    changed
}

/// Records real visible window moves so interactive WM drags on X11/Windows/macOS never trigger
/// blur auto-hide. Ignores no-op `Moved` events emitted by GTK `configure-event` on Wayland
/// focus changes (where coordinates remain unchanged).
pub fn on_window_moved(app: &AppHandle, position: PhysicalPosition<i32>) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    let desktop = app.state::<Desktop>();
    if record_geometry_change(&mut desktop.last_window_pos.lock().unwrap(), position) {
        *desktop.last_window_transform.lock().unwrap() = Some(Instant::now());
        desktop.focus_epoch.fetch_add(1, Ordering::SeqCst);
    }
}

/// Records real visible window resizes so interactive WM resizes never trigger blur auto-hide,
/// while ignoring unchanged `Resized` events emitted on GTK `configure-event` focus changes.
pub fn on_window_resized(app: &AppHandle, size: PhysicalSize<u32>) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    let desktop = app.state::<Desktop>();
    if record_geometry_change(&mut desktop.last_window_size.lock().unwrap(), size) {
        *desktop.last_window_transform.lock().unwrap() = Some(Instant::now());
        desktop.focus_epoch.fetch_add(1, Ordering::SeqCst);
    }
}

pub fn on_window_focus_changed(app: &AppHandle, focused: bool) {
    let desktop = app.state::<Desktop>();
    let epoch = desktop.focus_epoch.fetch_add(1, Ordering::SeqCst) + 1;
    if focused {
        desktop.is_focused.store(true, Ordering::SeqCst);
        *desktop.last_blur.lock().unwrap() = None;
        return;
    }
    desktop.is_focused.store(false, Ordering::SeqCst);
    let now = Instant::now();
    *desktop.last_blur.lock().unwrap() = Some(now);
    if desktop.always_on_top.load(Ordering::SeqCst)
        || desktop.native_dialog_depth.load(Ordering::SeqCst) > 0
        || desktop.drag_drop_active.load(Ordering::SeqCst)
    {
        return;
    }
    let wait = blur_hide_wait(
        now,
        *desktop.last_revealed.lock().unwrap(),
        *desktop.last_dialog_closed.lock().unwrap(),
        *desktop.last_drag_drop_ended.lock().unwrap(),
        *desktop.last_window_transform.lock().unwrap(),
    );
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(wait).await;
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            let desktop = app.state::<Desktop>();
            if desktop.focus_epoch.load(Ordering::SeqCst) != epoch
                || desktop.always_on_top.load(Ordering::SeqCst)
                || desktop.native_dialog_depth.load(Ordering::SeqCst) > 0
                || desktop.drag_drop_active.load(Ordering::SeqCst)
            {
                return;
            }
            if blur_hide_grace_active(
                Instant::now(),
                *desktop.last_dialog_closed.lock().unwrap(),
                *desktop.last_drag_drop_ended.lock().unwrap(),
                *desktop.last_window_transform.lock().unwrap(),
            ) {
                return;
            }
            let Some(window) = app.get_webview_window("main") else {
                return;
            };
            if window.is_visible().unwrap_or(false) && !is_window_focused(&window) {
                let _ = window.emit("panel-blur-hide", ());
            }
        });
    });
}

pub fn reveal(app: &AppHandle, token: Option<String>, opening: Opening) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window("main") else {
            return;
        };
        match opening {
            Opening::Quick | Opening::Focus | Opening::Call => {
                present(&handle, &window, token.as_deref());
                let _ = window.emit("panel-revealed", opening);
            }
            Opening::Panel if window.is_visible().unwrap_or(true) => {
                let _ = window.emit("panel-revealed", opening);
                present(&handle, &window, token.as_deref());
            }
            // A window hidden with an empty session waits in its launcher shape. The page grows it
            // back and answers "panel-ready"; showing it only then keeps the launcher's size, and
            // the place the window manager would give a window of that size, off the screen.
            Opening::Panel => {
                let shown = Arc::new(AtomicBool::new(false));
                let show = move || {
                    if shown.swap(true, Ordering::SeqCst) {
                        return;
                    }
                    let (app, token) = (handle.clone(), token.clone());
                    let _ = handle.run_on_main_thread(move || {
                        if let Some(window) = app.get_webview_window("main") {
                            present(&app, &window, token.as_deref());
                        }
                    });
                };
                let on_ready = show.clone();
                let ready = window.once("panel-ready", move |_| on_ready());
                let _ = window.emit("panel-revealed", opening);
                let listener = window.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(PANEL_READY_TIMEOUT);
                    listener.unlisten(ready);
                    show();
                });
            }
        }
    });
}

fn focus_window(window: &WebviewWindow) {
    let _ = window.set_focus();
    #[cfg(target_os = "windows")]
    if let Ok(hwnd) = window.hwnd() {
        // Re-assert foreground activation so global shortcuts, tray clicks, and drops reliably
        // raise Velt above other Windows apps.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(
                windows::Win32::Foundation::HWND(hwnd.0),
            );
        }
    }
}

/// Shows the window and gives it focus. Runs on the main thread.
fn present(app: &AppHandle, window: &WebviewWindow, token: Option<&str>) {
    let desktop = app.state::<Desktop>();
    desktop.focus_epoch.fetch_add(1, Ordering::SeqCst);
    *desktop.last_revealed.lock().unwrap() = Some(Instant::now());
    let always_on_top = desktop.always_on_top.load(Ordering::SeqCst);
    #[cfg(target_os = "linux")]
    if let Some(token) = token
        && let Ok(gtk_window) = window.gtk_window()
    {
        use gtk::prelude::GtkWindowExt;
        gtk_window.set_startup_id(token);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = token;
    let _ = window.unminimize();
    let _ = window.show();
    if always_on_top {
        let _ = window.set_always_on_top(true);
    }
    focus_window(window);
}

#[cfg(test)]
mod tests {
    use super::{
        BLUR_HIDE_DELAY, DIALOG_BLUR_GRACE, DRAG_DROP_BLUR_GRACE, Opening, QuickToggleAction,
        REVEAL_BLUR_GRACE, WINDOW_TRANSFORM_BLUR_GRACE, blur_hide_grace_active, blur_hide_wait,
        quick_toggle_action, record_geometry_change,
    };
    use std::{
        str::FromStr,
        time::{Duration, Instant},
    };
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};
    use velt_core::config::DEFAULT_SHORTCUT;

    #[test]
    fn default_shortcut_is_ctrl_shift_space() {
        let parsed = Shortcut::from_str(DEFAULT_SHORTCUT).unwrap();
        assert_eq!(
            parsed,
            Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space)
        );
    }

    #[test]
    fn launch_routes_to_text_call_or_panel() {
        let launch = |args: &[&str]| {
            Opening::from_launch_args(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(launch(&["velt"]), Opening::Panel);
        assert_eq!(launch(&["velt", "--background"]), Opening::Panel);
        assert_eq!(launch(&["velt", "--activation-token=abc"]), Opening::Panel);
        assert_eq!(launch(&["velt", "--call"]), Opening::Call);
        assert_eq!(launch(&["velt", "--show"]), Opening::Quick);
        assert_eq!(
            launch(&["velt", "--show", "--activation-token=abc"]),
            Opening::Quick
        );
        // The program name is not an argument.
        assert_eq!(launch(&["--show"]), Opening::Panel);
    }

    #[test]
    fn quick_toggle_hides_focused_focuses_unfocused_and_reveals_hidden() {
        assert_eq!(
            quick_toggle_action(false, false, false),
            QuickToggleAction::RevealQuick
        );
        assert_eq!(
            quick_toggle_action(false, true, true),
            QuickToggleAction::RevealQuick
        );
        assert_eq!(
            quick_toggle_action(true, true, false),
            QuickToggleAction::Hide
        );
        assert_eq!(
            quick_toggle_action(true, false, true),
            QuickToggleAction::Hide
        );
        assert_eq!(
            quick_toggle_action(true, false, false),
            QuickToggleAction::Focus
        );
    }

    #[test]
    fn blur_hide_wait_respects_reveal_dialog_drag_and_transform_grace_windows() {
        let now = Instant::now();
        assert_eq!(blur_hide_wait(now, None, None, None, None), BLUR_HIDE_DELAY);
        assert_eq!(
            blur_hide_wait(now, Some(now), None, None, None),
            REVEAL_BLUR_GRACE
        );
        assert_eq!(
            blur_hide_wait(now, None, Some(now), None, None),
            DIALOG_BLUR_GRACE
        );
        assert_eq!(
            blur_hide_wait(now, None, None, Some(now), None),
            DRAG_DROP_BLUR_GRACE
        );
        assert_eq!(
            blur_hide_wait(now, None, None, None, Some(now)),
            WINDOW_TRANSFORM_BLUR_GRACE
        );
        let old = now.checked_sub(Duration::from_secs(5));
        assert_eq!(blur_hide_wait(now, old, old, old, old), BLUR_HIDE_DELAY);
    }

    #[test]
    fn blur_hide_grace_active_covers_dialog_drag_and_window_transform() {
        let now = Instant::now();
        let old = now.checked_sub(Duration::from_secs(5));
        assert!(!blur_hide_grace_active(now, None, None, None));
        assert!(!blur_hide_grace_active(now, old, old, old));
        assert!(blur_hide_grace_active(now, Some(now), None, None));
        assert!(blur_hide_grace_active(now, None, Some(now), None));
        assert!(blur_hide_grace_active(now, None, None, Some(now)));
    }

    #[test]
    fn geometry_change_ignores_initial_and_identical_configure_events() {
        let mut pos = None;
        // First observation (e.g. reveal or first configure) is not treated as a move.
        assert!(!record_geometry_change(&mut pos, (0, 0)));
        // Repeated identical configure events (e.g. Wayland focus-out deactivation) are ignored.
        assert!(!record_geometry_change(&mut pos, (0, 0)));
        // An actual move is detected.
        assert!(record_geometry_change(&mut pos, (120, 80)));
        // Repeating the new coordinates is ignored.
        assert!(!record_geometry_change(&mut pos, (120, 80)));
    }
}
