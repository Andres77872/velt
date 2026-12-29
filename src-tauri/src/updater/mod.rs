mod detect;

use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use velt_core::session::Assistant;
use velt_desktop::updater::{Client, UpdateEvents};
pub use velt_desktop::updater::{TrayUpdateState, UpdaterService};

pub fn service(
    handle: &AppHandle,
    assistant: Arc<Assistant>,
    portable: bool,
) -> Arc<UpdaterService> {
    let binary = tauri::process::current_binary(&handle.env()).ok();
    let detected = detect::detect_install(handle, binary.as_deref(), portable);
    UpdaterService::new(
        handle.package_info().version.to_string(),
        Client::Tauri,
        detected,
        assistant,
    )
}

pub fn events(app: &AppHandle) -> UpdateEvents {
    let app = app.clone();
    Arc::new(move |snapshot| {
        let _ = app.emit_to("main", "update-state", &snapshot);
        crate::tray::sync_tray_menu(&app);
    })
}
