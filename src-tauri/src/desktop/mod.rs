#[cfg(target_os = "linux")]
mod clipboard;
#[cfg(target_os = "macos")]
mod pasteboard;
#[cfg(target_os = "linux")]
mod portal;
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
use std::{str::FromStr, sync::Mutex};
use tauri::{AppHandle, Emitter, Manager};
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
                        reveal(app, None);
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

pub fn reveal(app: &AppHandle, token: Option<String>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window("main") else {
            return;
        };
        #[cfg(target_os = "linux")]
        if let Some(token) = token.as_deref()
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
        let _ = window.emit("panel-revealed", ());
    });
}

#[cfg(test)]
mod tests {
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
}
