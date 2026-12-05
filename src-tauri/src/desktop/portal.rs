use super::{reveal, update};
use tauri::{AppHandle, Manager};

pub(super) async fn portal_loop(app: AppHandle, mut change: tokio::sync::watch::Receiver<String>) {
    loop {
        let requested = change.borrow_and_update().clone();
        let run = use_portal(&app, &requested, &mut change).await;
        if run.is_err() {
            update(&app, &requested, None, "shortcut.portal_unavailable");
            if change.changed().await.is_err() {
                return;
            }
        }
    }
}

async fn use_portal(
    app: &AppHandle,
    requested: &str,
    change: &mut tokio::sync::watch::Receiver<String>,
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
    let trigger = requested
        .split('+')
        .map(|key| match key.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => "CTRL".into(),
            "super" | "meta" | "cmd" => "LOGO".into(),
            "alt" | "option" => "ALT".into(),
            "shift" => "SHIFT".into(),
            "space" => "space".into(),
            _ => key.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("+");
    let label = app
        .state::<crate::state::Managed>()
        .config
        .language()
        .text("native.open");
    let shortcut = NewShortcut::new(ACTION, label).preferred_trigger(trigger.as_str());
    let bound = portal
        .bind_shortcuts(&session, &[shortcut], None, Default::default())
        .await?
        .response()?;
    let effective = bound
        .shortcuts()
        .iter()
        .find(|item| item.id() == ACTION)
        .map(|item| item.trigger_description().to_owned());
    let detail = if effective.is_some() {
        "shortcut.portal_active"
    } else {
        "shortcut.portal_unavailable"
    };
    update(app, requested, effective, detail);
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
                if event.shortcut_id() == ACTION
                    && expected_session.as_deref() == Some(event.session_handle().as_str())
                {
                    let token = event.options().get("activation_token")
                        .and_then(|value| value.downcast_ref::<ashpd::wire::Str>().ok())
                        .map(|value| value.as_str().to_owned());
                    reveal(app, token);
                }
            }
        }
    }
}
