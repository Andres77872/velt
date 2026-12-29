use super::{Bindings, Opening, ShortcutStatus, Shortcuts, reveal, toggle_quick, update};
use tauri::{AppHandle, Manager};
use velt_desktop::shortcuts::portal_trigger;

pub(super) async fn portal_loop(
    app: AppHandle,
    mut change: tokio::sync::watch::Receiver<Bindings>,
) {
    loop {
        let requested = change.borrow_and_update().clone();
        let run = use_portal(&app, &requested, &mut change).await;
        if run.is_err() {
            let mut unavailable = requested.waiting("shortcut.portal_unavailable");
            if !requested.call.is_empty() {
                unavailable.call.detail =
                    velt_core::locale::Message::new("shortcut.call_unavailable");
            }
            update(&app, unavailable);
            if change.changed().await.is_err() {
                return;
            }
        }
    }
}

async fn use_portal(
    app: &AppHandle,
    requested: &Bindings,
    change: &mut tokio::sync::watch::Receiver<Bindings>,
) -> ashpd::Result<()> {
    use ashpd::desktop::{
        CreateSessionOptions,
        global_shortcuts::{GlobalShortcuts, NewShortcut},
    };
    use futures_util::StreamExt;
    let id = app.config().identifier.clone();
    if let Ok(id) = id.as_str().try_into() {
        let _ = ashpd::register_host_app(id).await;
    }
    let portal = GlobalShortcuts::new().await?;
    let session = portal
        .create_session(CreateSessionOptions::default())
        .await?;
    const ACTION: &str = "velt-open";
    const CALL: &str = "velt-call";
    let trigger = portal_trigger(&requested.quick);
    let call_trigger = portal_trigger(&requested.call);
    let language = app.state::<crate::state::Managed>().config.language();
    let mut shortcuts = vec![
        NewShortcut::new(ACTION, language.text("native.open")).preferred_trigger(trigger.as_str()),
    ];
    if requested.call_available() {
        shortcuts.push(
            NewShortcut::new(CALL, language.text("voice.call_start"))
                .preferred_trigger(call_trigger.as_str()),
        );
    }
    let bound = portal
        .bind_shortcuts(&session, &shortcuts, None, Default::default())
        .await?
        .response()?;
    let binding = |id, key: &str, unavailable| {
        let effective = bound
            .shortcuts()
            .iter()
            .find(|item| item.id() == id && !item.trigger_description().is_empty())
            .map(|item| item.trigger_description().to_owned());
        let detail = if effective.is_some() {
            "shortcut.portal_active"
        } else {
            unavailable
        };
        ShortcutStatus::new(key, effective, detail)
    };
    let quick = binding(ACTION, &requested.quick, "shortcut.portal_unavailable");
    let call = binding(CALL, &requested.call, "shortcut.call_unavailable");
    let can_call = requested.call_available() && call.effective.is_some();
    update(app, Shortcuts { quick, call });
    let expected_session = serde_json::to_value(&session)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned));
    let mut activated = std::pin::pin!(portal.receive_activated().await?);
    loop {
        tokio::select! {
            _ = change.changed() => {
                let _ = session.close().await;
                return Ok(());
            }
            event = activated.next() => {
                let Some(event) = event else {
                    let _ = session.close().await;
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    return Ok(());
                };
                if expected_session.as_deref() == Some(event.session_handle().as_str()) {
                    let token = event.options().get("activation_token")
                        .and_then(|value| value.downcast_ref::<ashpd::wire::Str>().ok())
                        .map(|value| value.as_str().to_owned());
                    match event.shortcut_id() {
                        ACTION => toggle_quick(app, token),
                        CALL if can_call && !change.has_changed().unwrap_or(true) => reveal(app, token, Opening::Call),
                        _ => {}
                    }
                }
            }
        }
    }
}
