use crate::state::{Managed, dialog_worker, worker};
use std::path::Path;
use tauri::{
    AppHandle, State,
    ipc::{InvokeBody, Request, Response},
};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use velt_core::{
    Error, Result,
    attachments::{self, MAX_ATTACHMENTS, MAX_IMPORT_BYTES},
    session::Snapshot,
};

#[tauri::command]
pub(crate) async fn attach_file(handle: AppHandle, app: State<'_, Managed>) -> Result<Snapshot> {
    let app = app.inner().clone();
    dialog_worker(handle, move |handle| {
        let language = app.config.language();
        let selected = handle
            .dialog()
            .file()
            .set_title(language.text("native.attach_title"))
            .add_filter(
                language.text("native.attach_filter"),
                &[
                    "png", "jpg", "jpeg", "webp", "txt", "md", "rs", "json", "log",
                ],
            )
            .add_filter(language.text("native.all_files"), &["*"])
            .blocking_pick_file();
        let Some(path) = selected else {
            return Ok(app.snapshot());
        };
        let path = path
            .into_path()
            .map_err(|_| Error::message("error.local_file"))?;
        app.add_attachment(attachments::from_file(&path)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn attach_image(
    request: Request<'_>,
    app: State<'_, Managed>,
) -> Result<Snapshot> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err(Error::message("error.image_body"));
    };
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(Error::message("error.source_image_size"));
    }
    let bytes = bytes.clone();
    let app = app.inner().clone();
    worker(move || {
        let name = app.config.language().text("native.screenshot");
        app.add_attachment(attachments::from_image(name, bytes)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn clipboard_image(
    handle: AppHandle,
    app: State<'_, Managed>,
) -> Result<Snapshot> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    if let Some(item) = crate::desktop::read_clipboard_image(&handle).await {
        let app = app.inner().clone();
        return worker(move || {
            let name = app.config.language().text("native.screenshot");
            let attachment = match item {
                crate::desktop::ClipboardImage::Encoded(bytes) => {
                    attachments::from_image(name, bytes)?
                }
                crate::desktop::ClipboardImage::File(path) => attachments::from_image_file(&path)?,
            };
            app.add_attachment(attachment)
        })
        .await;
    }
    let app = app.inner().clone();
    worker(move || {
        let image = handle
            .clipboard()
            .read_image()
            .map_err(|_| Error::message("error.clipboard_image"))?;
        let mut attachment =
            attachments::from_rgba(image.width(), image.height(), image.rgba().to_vec())?;
        attachment.name = app.config.language().text("native.screenshot").to_owned();
        app.add_attachment(attachment)
    })
    .await
}

#[tauri::command]
pub(crate) async fn clipboard_text(handle: AppHandle, app: State<'_, Managed>) -> Result<Snapshot> {
    #[cfg(target_os = "linux")]
    if let Some(text) = crate::desktop::read_clipboard_text(&handle).await {
        let app = app.inner().clone();
        return worker(move || {
            let name = app.config.language().text("native.clipboard_text");
            app.add_attachment(attachments::from_pasted_text(name, text)?)
        })
        .await;
    }
    let app = app.inner().clone();
    worker(move || {
        let text = handle
            .clipboard()
            .read_text()
            .map_err(|_| Error::message("error.clipboard_text"))?;
        let name = app.config.language().text("native.clipboard_text");
        app.add_attachment(attachments::from_pasted_text(name, text)?)
    })
    .await
}

/// Keeps text pasted in the question field that does not fit there.
#[tauri::command]
pub(crate) async fn attach_text(app: State<'_, Managed>, text: String) -> Result<Snapshot> {
    let app = app.inner().clone();
    worker(move || {
        let name = app.config.language().text("native.clipboard_text");
        app.add_attachment(attachments::from_pasted_text(name, text)?)
    })
    .await
}

/// Reports which kinds of content the clipboard offers, from its type list only: it never
/// reads the clipboard's contents. `change` moves whenever the clipboard changes owner.
#[tauri::command]
pub(crate) async fn clipboard_probe(handle: AppHandle) -> crate::desktop::ClipboardProbe {
    crate::desktop::clipboard_probe(&handle).await
}

#[tauri::command]
pub(crate) fn remove_attachment(app: State<'_, Managed>, id: String) -> Snapshot {
    app.remove_attachment(&id)
}

#[tauri::command]
pub(crate) async fn attach_paths(
    app: State<'_, Managed>,
    paths: Vec<String>,
) -> Result<Snapshot> {
    if paths.is_empty() {
        return Ok(app.snapshot());
    }
    if paths.len() > MAX_ATTACHMENTS {
        return Err(Error::message("error.attachment_limit"));
    }
    let app = app.inner().clone();
    worker(move || {
        let mut items = Vec::with_capacity(paths.len());
        for raw in &paths {
            items.push(attachments::from_file(Path::new(raw))?);
        }
        app.add_attachments(items)
    })
    .await
}

#[tauri::command]
pub(crate) fn get_attachment_image(app: State<'_, Managed>, id: String) -> Result<Response> {
    let (bytes, _) = app.attachment_image(&id)?;
    Ok(Response::new(bytes))
}
