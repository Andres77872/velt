use crate::state::{Managed, ManagedUpdater, worker};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use velt_core::{Result, config::SettingsView, update::UpdateSnapshot};

#[tauri::command]
pub(crate) fn get_update_state(updater: State<'_, ManagedUpdater>) -> UpdateSnapshot {
    updater.snapshot()
}

#[tauri::command]
pub(crate) async fn check_for_updates(
    handle: AppHandle,
    updater: State<'_, ManagedUpdater>,
) -> Result<UpdateSnapshot> {
    Ok(updater
        .inner()
        .check(&crate::updater::events(&handle), true)
        .await)
}

#[tauri::command]
pub(crate) async fn set_auto_update_check(
    app: State<'_, Managed>,
    enabled: bool,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    worker(move || app.config.set_auto_update_check(enabled)).await
}

#[tauri::command]
pub(crate) async fn skip_update_version(
    handle: AppHandle,
    app: State<'_, Managed>,
    updater: State<'_, ManagedUpdater>,
    version: Option<String>,
) -> Result<SettingsView> {
    let app = app.inner().clone();
    let settings = worker(move || app.config.set_skipped_version(version)).await?;
    updater.sync_skipped(&crate::updater::events(&handle));
    Ok(settings)
}

#[tauri::command]
pub(crate) async fn install_update(
    handle: AppHandle,
    updater: State<'_, ManagedUpdater>,
) -> Result<UpdateSnapshot> {
    updater
        .inner()
        .install(&crate::updater::events(&handle))
        .await
}

#[tauri::command]
pub(crate) fn cancel_update_download(updater: State<'_, ManagedUpdater>) -> UpdateSnapshot {
    updater.cancel_download()
}

#[tauri::command]
pub(crate) fn restart_for_update(
    handle: AppHandle,
    updater: State<'_, ManagedUpdater>,
) -> Result<()> {
    updater.prepare_restart()?;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        handle.request_restart();
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn open_release_page(
    handle: AppHandle,
    updater: State<'_, ManagedUpdater>,
) -> Result<()> {
    handle
        .opener()
        .open_url(updater.release_url(), None::<&str>)
        .map_err(|_| velt_core::Error::message("error.update_release_open"))
}
