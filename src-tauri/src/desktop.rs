use velt_core::locale::Message;
use serde::Serialize;
use std::{str::FromStr, sync::Mutex};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

#[derive(Clone, Serialize)]
pub struct ShortcutStatus {
    pub requested: String,
    pub effective: Option<String>,
    pub detail: Message,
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

fn update(app: &AppHandle, requested: &str, effective: Option<String>, detail: &'static str) {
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
            tauri::async_runtime::spawn(portal_loop(app.clone(), receiver));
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
        let _ = window.emit("panel-revealed", ());
    });
}

#[cfg(target_os = "linux")]
pub enum ClipboardImage {
    Encoded(Vec<u8>),
    File(std::path::PathBuf),
}

#[cfg(target_os = "linux")]
async fn gtk_request<T: Send + 'static>(
    app: &AppHandle,
    request: impl FnOnce(gtk::Clipboard, tokio::sync::oneshot::Sender<Option<T>>) + Send + 'static,
) -> Option<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    if app
        .run_on_main_thread(move || {
            let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
            request(clipboard, tx);
        })
        .is_err()
    {
        return None;
    }
    tokio::time::timeout(std::time::Duration::from_secs(2), rx)
        .await
        .ok()
        .and_then(std::result::Result::ok)
        .flatten()
}

#[cfg(target_os = "linux")]
pub async fn read_clipboard_image(app: &AppHandle) -> Option<ClipboardImage> {
    for mime in ["image/png", "image/jpeg", "image/webp"] {
        let bytes = gtk_request(app, move |clipboard, tx| {
            let target = gtk::gdk::Atom::intern(mime);
            clipboard.request_contents(&target, move |_, data| {
                let bytes = (data.length() > 0)
                    .then(|| data.data())
                    .filter(|b| !b.is_empty());
                let _ = tx.send(bytes);
            });
        })
        .await;
        if let Some(bytes) = bytes {
            return Some(ClipboardImage::Encoded(bytes));
        }
    }
    let png = gtk_request(app, |clipboard, tx| {
        clipboard.request_image(move |_, pixbuf| {
            let bytes = pixbuf
                .and_then(|image| image.save_to_bufferv("png", &[]).ok())
                .filter(|b| !b.is_empty());
            let _ = tx.send(bytes);
        });
    })
    .await;
    if let Some(bytes) = png {
        return Some(ClipboardImage::Encoded(bytes));
    }
    let uris = gtk_request(app, |clipboard, tx| {
        clipboard.request_uris(move |_, uris| {
            let list: Vec<String> = uris.iter().map(ToString::to_string).collect();
            let _ = tx.send((!list.is_empty()).then_some(list));
        });
    })
    .await;
    if let Some(uris) = uris {
        for uri in uris {
            if let Some(path) = velt_core::attachments::file_uri_to_path(&uri)
                && velt_core::attachments::is_image_path(&path)
            {
                return Some(ClipboardImage::File(path));
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
pub async fn read_clipboard_text(app: &AppHandle) -> Option<String> {
    gtk_request(app, |clipboard, tx| {
        clipboard.request_text(move |_, text| {
            let _ = tx.send(text.map(str::to_owned).filter(|s| !s.is_empty()));
        });
    })
    .await
}

#[cfg(target_os = "linux")]
async fn portal_loop(app: AppHandle, mut change: tokio::sync::watch::Receiver<String>) {
    loop {
        let requested = change.borrow_and_update().clone();
        let run = use_portal(&app, &requested, &mut change).await;
        if run.is_err() {
            update(&app, &requested, None, "shortcut.portal_unavailable");
            if change.changed().await.is_err() {
                return;
            }
        }
    }
}

#[cfg(target_os = "linux")]
async fn use_portal(
    app: &AppHandle,
    requested: &str,
    change: &mut tokio::sync::watch::Receiver<String>,
) -> ashpd::Result<()> {
    use ashpd::desktop::{
        CreateSessionOptions,
        global_shortcuts::{GlobalShortcuts, NewShortcut},
    };
    use futures_util::StreamExt;
    let id = app.config().identifier.clone();
    if let Ok(id) = id.as_str().try_into() {
        let _ = ashpd::register_host_app(id).await;
    }
    let portal = GlobalShortcuts::new().await?;
    let session = portal
        .create_session(CreateSessionOptions::default())
        .await?;
    const ACTION: &str = "velt-open";
    let trigger = requested
        .split('+')
        .map(|key| match key.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => "CTRL".into(),
            "super" | "meta" | "cmd" => "LOGO".into(),
            "alt" | "option" => "ALT".into(),
            "shift" => "SHIFT".into(),
            "space" => "space".into(),
            _ => key.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("+");
    let label = app
        .state::<crate::Managed>()
        .config
        .language()
        .text("native.open");
    let shortcut = NewShortcut::new(ACTION, label).preferred_trigger(trigger.as_str());
    let bound = portal
        .bind_shortcuts(&session, &[shortcut], None, Default::default())
        .await?
        .response()?;
    let effective = bound
        .shortcuts()
        .iter()
        .find(|item| item.id() == ACTION)
        .map(|item| item.trigger_description().to_owned());
    let detail = if effective.is_some() {
        "shortcut.portal_active"
    } else {
        "shortcut.portal_unavailable"
    };
    update(app, requested, effective, detail);
    let expected_session = serde_json::to_value(&session)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned));
    let mut activated = std::pin::pin!(portal.receive_activated().await?);
    loop {
        tokio::select! {
            _ = change.changed() => {
                let _ = session.close().await;
                return Ok(());
            }
            event = activated.next() => {
                let Some(event) = event else {
                    let _ = session.close().await;
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    return Ok(());
                };
                if event.shortcut_id() == ACTION
                    && expected_session.as_deref() == Some(event.session_handle().as_str())
                {
                    let token = event.options().get("activation_token")
                        .and_then(|value| value.downcast_ref::<ashpd::wire::Str>().ok())
                        .map(|value| value.as_str().to_owned());
                    reveal(app, token);
                }
            }
        }
    }
}
