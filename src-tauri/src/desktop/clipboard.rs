use super::ClipboardProbe;
use gtk::glib::prelude::ObjectExt;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use tauri::AppHandle;

const TEXT_TARGETS: [&str; 5] = [
    "UTF8_STRING",
    "text/plain",
    "text/plain;charset=utf-8",
    "STRING",
    "TEXT",
];

/// Bumped by GtkClipboard's `owner-change` signal, connected on the first probe.
static CLIPBOARD_CHANGES: AtomicU64 = AtomicU64::new(0);
static WATCHING_CLIPBOARD: AtomicBool = AtomicBool::new(false);

pub enum ClipboardImage {
    Encoded(Vec<u8>),
    File(PathBuf),
}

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

pub async fn read_clipboard_text(app: &AppHandle) -> Option<String> {
    gtk_request(app, |clipboard, tx| {
        clipboard.request_text(move |_, text| {
            let _ = tx.send(text.map(str::to_owned).filter(|s| !s.is_empty()));
        });
    })
    .await
}

/// Checks the clipboard's offered targets without transferring any of its data. This is the
/// `TARGETS` request `gtk_clipboard_request_targets` makes (gtk-rs 0.18 has no binding for it).
pub async fn probe(app: &AppHandle) -> ClipboardProbe {
    let targets = gtk_request(app, |clipboard, tx| {
        if !WATCHING_CLIPBOARD.swap(true, Ordering::AcqRel) {
            clipboard.connect_local("owner-change", false, |_| {
                CLIPBOARD_CHANGES.fetch_add(1, Ordering::Relaxed);
                None
            });
        }
        clipboard.request_contents(&gtk::gdk::Atom::intern("TARGETS"), move |_, data| {
            let names: Vec<String> = data
                .targets()
                .unwrap_or_default()
                .into_iter()
                .map(|atom| atom.name().to_string())
                .collect();
            let _ = tx.send(Some(names));
        });
    })
    .await
    .unwrap_or_default();
    ClipboardProbe {
        image: targets.iter().any(|name| name.starts_with("image/")),
        text: targets
            .iter()
            .any(|name| TEXT_TARGETS.contains(&name.as_str())),
        change: CLIPBOARD_CHANGES.load(Ordering::Relaxed),
    }
}
