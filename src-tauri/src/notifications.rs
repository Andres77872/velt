use crate::{desktop, state::Managed};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use velt_core::session::Event;

const ANSWER_READY: i32 = 1;

/// Observe completed chat snapshots in the host. Hidden webviews may pause their
/// event loop. A later follow-up snapshot must not generate a second notification.
#[derive(Default)]
pub(crate) struct AnswerNotices {
    last_completed: Mutex<String>,
}

impl AnswerNotices {
    pub(crate) fn observe(&self, handle: &AppHandle, event: &Event) {
        let Event::Snapshot { snapshot } = event else {
            return;
        };
        let Some(turn) = snapshot.turns.last() else {
            return;
        };
        if turn.state != "complete" || turn.voice_mode || turn.answer.trim().is_empty() {
            return;
        }
        {
            let mut last = self.last_completed.lock().unwrap();
            if *last == turn.id {
                return;
            }
            last.clone_from(&turn.id);
        }
        let app = handle.state::<Managed>();
        if !app.config.notify_when_hidden() {
            return;
        }
        let Some(window) = handle.get_webview_window("main") else {
            return;
        };
        if !matches!(window.is_visible(), Ok(false)) {
            return;
        }
        // The OS notification service gets a fixed string only. The turn and
        // its metadata stay in the process, even if the desktop stores a log.
        let _ = handle
            .notification()
            .builder()
            .id(ANSWER_READY)
            .title("Velt")
            .body(app.config.language().text("native.notify_done"))
            .show();
    }
}

pub(crate) fn init(handle: &AppHandle) {
    let app = handle.clone();
    let _ = handle.notification().on_action(move |action| {
        if action.action_id() == "tap"
            && action
                .notification()
                .is_some_and(|n| n.id() == ANSWER_READY)
        {
            desktop::reveal(&app, None, desktop::Opening::Panel);
        }
    });
}

pub(crate) fn dismiss(handle: &AppHandle) {
    let _ = handle.notification().remove_active(vec![ANSWER_READY]);
}
