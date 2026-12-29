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
use tauri::{AppHandle, Manager, State};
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
            initial_call: handle
                .state::<desktop::Desktop>()
                .initial_call
                .swap(false, std::sync::atomic::Ordering::AcqRel),
            update: updater.snapshot(),
            voice: audio.snapshot(),
        })
    })
    .await
}

#[tauri::command]
pub(crate) fn announce_answer_ready(app: State<'_, Managed>, window: tauri::WebviewWindow) -> bool {
    // WebKitGTK can expose a live region without sending an announcement to Orca.
    // Only announce a fixed, localized status. Never forward the question or answer.
    #[cfg(target_os = "linux")]
    {
        use gtk::{glib::subclass::signal::SignalId, prelude::*};
        let Ok(panel) = window.gtk_window() else {
            return false;
        };
        let Some(accessible) = panel.accessible() else {
            return false;
        };
        let message = app.config.language().text("app.reply_ready_hint");
        // Look up the signal at runtime to support systems with older ATK libraries.
        if SignalId::lookup("notification", accessible.type_()).is_some() {
            const ATK_LIVE_POLITE: i32 = 1;
            accessible.emit_by_name::<()>("notification", &[&message, &ATK_LIVE_POLITE]);
            return true;
        }
        if SignalId::lookup("announcement", accessible.type_()).is_some() {
            accessible.emit_by_name::<()>("announcement", &[&message]);
            return true;
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (app, window);
    false
}

#[tauri::command]
pub(crate) fn hide_panel(handle: AppHandle, window: tauri::WebviewWindow) -> Result<()> {
    desktop::hide_webview_window(&handle, &window)
        .map_err(|_| Error::message("error.panel_hide"))
}

#[tauri::command]
pub(crate) fn quit(handle: AppHandle, audio: State<'_, ManagedAudio>) {
    audio.shutdown(&crate::voice::host(&handle));
    handle.exit(0);
}
