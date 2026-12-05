use std::path::PathBuf;
use tauri::AppHandle;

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
