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
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Listener, Manager, WebviewWindow};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use velt_core::locale::Message;

#[derive(Clone, Serialize)]
pub struct ShortcutStatus {
    pub requested: String,
    pub effective: Option<String>,
    pub detail: Message,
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
    status: Mutex<ShortcutStatus>,
    native: Mutex<Option<Shortcut>>,
    #[cfg(target_os = "linux")]
    portal: Mutex<Option<tokio::sync::watch::Sender<String>>>,
}

impl Desktop {
    pub fn new(shortcut: String) -> Self {
        Self {
            status: Mutex::new(ShortcutStatus {
                requested: shortcut,
                effective: None,
                detail: Message::new("shortcut.binding"),
            }),
            native: Mutex::new(None),
            #[cfg(target_os = "linux")]
            portal: Mutex::new(None),
        }
    }
}

pub fn status(app: &AppHandle) -> ShortcutStatus {
    app.state::<Desktop>().status.lock().unwrap().clone()
}

pub(super) fn update(
    app: &AppHandle,
    requested: &str,
    effective: Option<String>,
    detail: &'static str,
) {
    let state = app.state::<Desktop>();
    let mut status = state.status.lock().unwrap();
    if status.requested != requested {
        return;
    }
    status.effective = effective;
    status.detail = Message::new(detail);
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
        app.plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _, event| {
                    if event.state() == ShortcutState::Pressed {
                        reveal(app, None, Opening::Quick);
                    }
                })
                .build(),
        )?;
    }
    Ok(())
}

pub fn bind(app: &AppHandle, requested: String) {
    app.state::<Desktop>().status.lock().unwrap().requested = requested.clone();
    #[cfg(target_os = "linux")]
    if is_wayland() {
        update(app, &requested, None, "shortcut.portal_wait");
        let desktop = app.state::<Desktop>();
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
    let parsed = match Shortcut::from_str(&requested) {
        Ok(parsed) => parsed,
        Err(_) => {
            update(app, &requested, None, "shortcut.invalid");
            return;
        }
    };
    // Global shortcut registration dispatches to the main thread itself.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let desktop = app.state::<Desktop>();
        let mut current = desktop.native.lock().unwrap();
        if desktop.status.lock().unwrap().requested != requested {
            return;
        }
        if current.as_ref() == Some(&parsed) {
            update(&app, &requested, Some(requested.clone()), "shortcut.system");
            return;
        }
        if app.global_shortcut().register(parsed).is_ok() {
            if let Some(previous) = current.replace(parsed) {
                let _ = app.global_shortcut().unregister(previous);
            }
            update(&app, &requested, Some(requested.clone()), "shortcut.system");
        } else {
            update(
                &app,
                &requested,
                current.map(|shortcut| shortcut.into_string()),
                "shortcut.conflict",
            );
        }
    });
}

/// What a reveal opens. The global shortcut asks for the quick input, which is the one-row
/// launcher while the session is empty. Opening the app itself (the tray, a launch) asks for the
/// full panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    Quick,
    Panel,
}

impl Opening {
    /// `velt --show` is what a desktop keyboard shortcut runs where Velt cannot register its own,
    /// so it stands in for the global shortcut. Any other launch opens the panel.
    pub fn from_launch_args(args: &[String]) -> Self {
        if args.iter().skip(1).any(|arg| arg == "--show") {
            Self::Quick
        } else {
            Self::Panel
        }
    }
}

/// How long a hidden window waits for the page to put it back into its panel shape before it is
/// shown anyway. The page answers within a few milliseconds; one that is still loading never does.
const PANEL_READY_TIMEOUT: Duration = Duration::from_millis(50);

pub fn reveal(app: &AppHandle, token: Option<String>, opening: Opening) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window("main") else {
            return;
        };
        match opening {
            Opening::Quick => {
                present(&window, token.as_deref());
                let _ = window.emit("panel-revealed", opening);
            }
            Opening::Panel if window.is_visible().unwrap_or(true) => {
                let _ = window.emit("panel-revealed", opening);
                present(&window, token.as_deref());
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
                            present(&window, token.as_deref());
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

/// Shows the window and gives it focus. Runs on the main thread.
fn present(window: &WebviewWindow, token: Option<&str>) {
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
    let _ = window.set_focus();
    #[cfg(target_os = "windows")]
    if let Ok(hwnd) = window.hwnd() {
        // Re-assert foreground activation so global shortcuts and tray clicks reliably raise
        // Velt above other Windows apps.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(
                windows::Win32::Foundation::HWND(hwnd.0),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Opening;
    use std::str::FromStr;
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
    fn only_a_show_launch_asks_for_the_quick_input() {
        let launch = |args: &[&str]| {
            Opening::from_launch_args(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(launch(&["velt"]), Opening::Panel);
        assert_eq!(launch(&["velt", "--background"]), Opening::Panel);
        assert_eq!(launch(&["velt", "--activation-token=abc"]), Opening::Panel);
        assert_eq!(launch(&["velt", "--show"]), Opening::Quick);
        assert_eq!(launch(&["velt", "--show", "--activation-token=abc"]), Opening::Quick);
        // The program name is not an argument.
        assert_eq!(launch(&["--show"]), Opening::Panel);
    }
}
