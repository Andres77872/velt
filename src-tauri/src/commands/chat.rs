use crate::state::{Managed, ManagedAudio, dialog_worker, worker};
use tauri::{AppHandle, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use velt_core::{
    Error, Result,
    session::{Ask, ChatChange, Snapshot},
};

#[tauri::command]
pub(crate) fn draft(app: State<'_, Managed>, text: String) {
    app.save_draft(text);
}

#[tauri::command]
pub(crate) fn get_session(app: State<'_, Managed>) -> Snapshot {
    app.snapshot()
}

#[tauri::command]
pub(crate) async fn ask(app: State<'_, Managed>, input: Ask) -> Result<Snapshot> {
    app.inner().ask(input).await
}

#[tauri::command]
pub(crate) async fn retry(app: State<'_, Managed>, without_search: bool) -> Result<Snapshot> {
    app.inner().retry(without_search).await
}

#[tauri::command]
pub(crate) async fn regenerate(app: State<'_, Managed>, id: String) -> Result<Snapshot> {
    app.inner().regenerate(id).await
}

#[tauri::command]
pub(crate) fn preview_exchange(app: State<'_, Managed>, id: String) -> Result<String> {
    app.exchange_markdown(&id)
}

#[tauri::command]
pub(crate) async fn export_exchange(
    handle: AppHandle,
    app: State<'_, Managed>,
    id: String,
) -> Result<bool> {
    let app = app.inner().clone();
    dialog_worker(handle, move |handle| {
        let selected = handle
            .dialog()
            .file()
            .set_title(app.config.language().text("chat.export"))
            .set_file_name("Velt.md")
            .add_filter("Markdown", &["md"])
            .blocking_save_file();
        let Some(file) = selected else {
            return Ok(false);
        };
        let path = file
            .into_path()
            .map_err(|_| Error::message("error.local_file"))?;
        app.export_exchange(&id, &path)?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub(crate) fn stop(app: State<'_, Managed>) -> Snapshot {
    app.stop()
}

#[tauri::command]
pub(crate) fn new_chat(
    handle: AppHandle,
    app: State<'_, Managed>,
    audio: State<'_, ManagedAudio>,
) -> Snapshot {
    audio.on_new_chat(&crate::voice::host(&handle));
    app.new_chat()
}

#[tauri::command]
pub(crate) fn previous_chat_mismatch(app: State<'_, Managed>) -> Option<String> {
    app.previous_chat_mismatch()
}

#[tauri::command]
pub(crate) async fn change_chat(
    handle: AppHandle,
    app: State<'_, Managed>,
    audio: State<'_, ManagedAudio>,
    change: ChatChange,
    draft: String,
) -> Result<Snapshot> {
    if !matches!(change, ChatChange::Forget) {
        audio.on_new_chat(&crate::voice::host(&handle));
    }
    let app = app.inner().clone();
    worker(move || app.change_chat(change, draft)).await
}

#[tauri::command]
pub(crate) async fn copy_text(handle: AppHandle, value: String) -> Result<()> {
    if value.len() > 256 * 1024 {
        return Err(Error::message("error.copy_size"));
    }
    worker(move || {
        handle
            .clipboard()
            .write_text(value)
            .map_err(|_| Error::message("error.clipboard_write"))
    })
    .await
}

#[tauri::command]
pub(crate) fn open_citation(
    handle: AppHandle,
    app: State<'_, Managed>,
    turn_id: String,
    id: String,
) -> Result<()> {
    let url = app.citation_url(&turn_id, &id)?;
    handle
        .opener()
        .open_url(url, None::<&str>)
        .map_err(|_| Error::message("error.citation_open"))
}
