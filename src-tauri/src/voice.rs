//! Translate the shared desktop voice events to the original Tauri IPC contract.
use std::sync::Arc;
use tauri::{
    AppHandle, Emitter,
    ipc::{Channel, Response},
};
use velt_desktop::{LevelSink, VoiceHost};

pub(crate) fn host(app: &AppHandle) -> VoiceHost {
    let events = app.clone();
    let tray = app.clone();
    VoiceHost::new(
        tauri::async_runtime::handle().inner().clone(),
        move |event| {
            let _ = events.emit_to("main", "voice-event", event);
        },
        move || crate::tray::sync_tray_menu(&tray),
    )
}

pub(crate) fn levels(channel: Channel<Response>) -> LevelSink {
    Arc::new(move |frame| channel.send(Response::new(frame.to_vec())).is_ok())
}
