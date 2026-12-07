pub(crate) mod attachments;
pub(crate) mod audio;
pub(crate) mod chat;
pub(crate) mod prompt_commands;
pub(crate) mod settings;
pub(crate) mod skills;
pub(crate) mod updates;

use crate::{
    desktop,
    state::{Bootstrap, Managed, ManagedAudio, ManagedUpdater, worker},
};
use tauri::{AppHandle, State};
use velt_core::{Error, Result};

#[tauri::command]
pub(crate) async fn bootstrap(
    handle: AppHandle,
    app: State<'_, Managed>,
    updater: State<'_, ManagedUpdater>,
    audio: State<'_, ManagedAudio>,
) -> Result<Bootstrap> {
    let app = app.inner().clone();
    let updater = updater.inner().clone();
    let audio = audio.inner().clone();
    worker(move || {
        let settings = app.config.view();
        Ok(Bootstrap {
            session: app.snapshot(),
            skills: app.skills.list(&settings.disabled_skills),
            commands: app.list_commands(),
            settings,
            shortcut: desktop::status(&handle),
            update: updater.snapshot(),
            voice: audio.snapshot(),
        })
    })
    .await
}

#[tauri::command]
pub(crate) fn hide_panel(handle: AppHandle, window: tauri::WebviewWindow) -> Result<()> {
    desktop::hide_webview_window(&handle, &window)
        .map_err(|_| Error::message("error.panel_hide"))
}

#[tauri::command]
pub(crate) fn quit(handle: AppHandle, audio: State<'_, ManagedAudio>) {
    audio.shutdown(&handle);
    handle.exit(0);
}
