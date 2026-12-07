use crate::state::{Managed, dialog_worker, worker};
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use velt_core::{
    Error, Result,
    commands::{CommandView, ImportCommandsSummary, SaveCommandInput},
};

#[derive(Serialize)]
pub(crate) struct ImportCommandsResult {
    pub(crate) commands: Vec<CommandView>,
    pub(crate) summary: ImportCommandsSummary,
}

#[tauri::command]
pub(crate) async fn list_commands(app: State<'_, Managed>) -> Result<Vec<CommandView>> {
    let app = app.inner().clone();
    worker(move || Ok(app.list_commands())).await
}

#[tauri::command]
pub(crate) async fn save_command(
    app: State<'_, Managed>,
    input: SaveCommandInput,
) -> Result<Vec<CommandView>> {
    let app = app.inner().clone();
    worker(move || {
        app.commands.save(input)?;
        Ok(app.list_commands())
    })
    .await
}

#[tauri::command]
pub(crate) async fn toggle_command(
    app: State<'_, Managed>,
    id: String,
    enabled: bool,
) -> Result<Vec<CommandView>> {
    let app = app.inner().clone();
    worker(move || {
        app.commands.toggle(&id, enabled)?;
        Ok(app.list_commands())
    })
    .await
}

#[tauri::command]
pub(crate) async fn reset_command(
    app: State<'_, Managed>,
    id: String,
) -> Result<Vec<CommandView>> {
    let app = app.inner().clone();
    worker(move || {
        app.commands.reset(&id)?;
        Ok(app.list_commands())
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_command(
    app: State<'_, Managed>,
    id: String,
) -> Result<Vec<CommandView>> {
    let app = app.inner().clone();
    worker(move || {
        app.commands.delete(&id)?;
        app.command_usage.remove(&id);
        Ok(app.list_commands())
    })
    .await
}

#[tauri::command]
pub(crate) async fn export_commands(handle: AppHandle, app: State<'_, Managed>) -> Result<bool> {
    let app = app.inner().clone();
    dialog_worker(handle, move |handle| {
        let selected = handle
            .dialog()
            .file()
            .set_title(app.config.language().text("native.commands_export_title"))
            .set_file_name("velt-commands.json")
            .add_filter("JSON", &["json"])
            .blocking_save_file();
        let Some(path) = selected else {
            return Ok(false);
        };
        let path = path
            .into_path()
            .map_err(|_| Error::message("error.local_file"))?;
        app.commands.export_to(&path)?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub(crate) async fn import_commands(
    handle: AppHandle,
    app: State<'_, Managed>,
) -> Result<Option<ImportCommandsResult>> {
    let app = app.inner().clone();
    dialog_worker(handle, move |handle| {
        let selected = handle
            .dialog()
            .file()
            .set_title(app.config.language().text("native.commands_import_title"))
            .add_filter("JSON", &["json"])
            .blocking_pick_file();
        let Some(path) = selected else {
            return Ok(None);
        };
        let path = path
            .into_path()
            .map_err(|_| Error::message("error.local_file"))?;
        let summary = app.commands.import_from(&path)?;
        Ok(Some(ImportCommandsResult {
            commands: app.list_commands(),
            summary,
        }))
    })
    .await
}
