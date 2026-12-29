use crate::{desktop::Shortcuts, updater::UpdaterService};
use serde::Serialize;
use std::sync::Arc;
use velt_core::{
    Error, Result,
    audio::VoiceSnapshot,
    commands::CommandView,
    config::SettingsView,
    session::{Assistant, Snapshot},
    skills::SkillSummary,
    update::UpdateSnapshot,
};
use velt_desktop::audio::AudioService;

pub(crate) type Managed = Arc<Assistant>;
pub(crate) type ManagedUpdater = Arc<UpdaterService>;
pub(crate) type ManagedAudio = Arc<AudioService>;

#[derive(Serialize)]
pub(crate) struct Bootstrap {
    pub(crate) session: Snapshot,
    pub(crate) settings: SettingsView,
    pub(crate) skills: Vec<SkillSummary>,
    pub(crate) commands: Vec<CommandView>,
    pub(crate) shortcut: Shortcuts,
    pub(crate) initial_call: bool,
    pub(crate) update: UpdateSnapshot,
    pub(crate) voice: VoiceSnapshot,
}

pub(crate) async fn worker<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|_| Error::message("error.worker"))?
}

/// Runs a blocking native dialog operation. On Windows, `rfd` initializes COM as
/// `COINIT_APARTMENTTHREADED` on the calling thread; isolating dialogs on a dedicated short-lived
/// OS thread avoids polluting Tokio's blocking pool across WASAPI / COM calls.
/// Suppresses blur auto-hide for the lifetime of the dialog and briefly after it closes.
pub(crate) async fn dialog_worker<T: Send + 'static>(
    handle: tauri::AppHandle,
    operation: impl FnOnce(tauri::AppHandle) -> Result<T> + Send + 'static,
) -> Result<T> {
    let _guard = crate::desktop::enter_native_dialog(&handle);
    #[cfg(target_os = "windows")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("velt-dialog".into())
            .spawn(move || {
                let _ = tx.send(operation(handle));
            })
            .map_err(|_| Error::message("error.worker"))?;
        rx.await.map_err(|_| Error::message("error.worker"))?
    }
    #[cfg(not(target_os = "windows"))]
    {
        worker(move || operation(handle)).await
    }
}
