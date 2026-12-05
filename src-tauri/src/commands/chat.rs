use crate::state::{Managed, ManagedAudio, worker};
use tauri::{AppHandle, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_opener::OpenerExt;
use velt_core::{
    Error, Result,
    session::{Ask, Snapshot},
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
pub(crate) fn stop(app: State<'_, Managed>) -> Snapshot {
    app.stop()
}

#[tauri::command]
pub(crate) fn new_chat(
    handle: AppHandle,
    app: State<'_, Managed>,
    audio: State<'_, ManagedAudio>,
) -> Snapshot {
    audio.on_new_chat(&handle);
    app.new_chat()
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
