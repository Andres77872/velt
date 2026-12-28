use super::{Bindings, Opening, ShortcutStatus, Shortcuts, reveal, toggle_quick, update};
use tauri::{AppHandle, Manager};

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

/// Turns a shortcut in the global-shortcut plugin's syntax (`Ctrl+Shift+Space`) into a portal
/// trigger: freedesktop modifier names and an XKB keysym (`CTRL+SHIFT+space`).
fn portal_trigger(shortcut: &str) -> String {
    shortcut
        .split('+')
        .map(str::trim)
        .map(|key| {
            let lower = key.to_ascii_lowercase();
            let keysym = match lower.as_str() {
                "control" | "ctrl" | "commandorcontrol" | "commandorctrl" | "cmdorctrl"
                | "cmdorcontrol" => "CTRL",
                "super" | "meta" | "cmd" | "command" => "LOGO",
                "alt" | "option" => "ALT",
                "shift" => "SHIFT",
                "space" => "space",
                "enter" | "return" => "Return",
                "backspace" => "BackSpace",
                "tab" => "Tab",
                "delete" => "Delete",
                "home" => "Home",
                "end" => "End",
                "pageup" => "Page_Up",
                "pagedown" => "Page_Down",
                "arrowup" | "up" => "Up",
                "arrowdown" | "down" => "Down",
                "arrowleft" | "left" => "Left",
                "arrowright" | "right" => "Right",
                "minus" => "minus",
                "equal" => "equal",
                "bracketleft" => "bracketleft",
                "bracketright" => "bracketright",
                "backslash" => "backslash",
                "semicolon" => "semicolon",
                "quote" => "apostrophe",
                "comma" => "comma",
                "period" => "period",
                "slash" => "slash",
                "backquote" => "grave",
                _ => {
                    // Letters are lowercase keysyms; `KeyA` and `Digit1` are plugin spellings.
                    let bare = lower
                        .strip_prefix("key")
                        .or_else(|| lower.strip_prefix("digit"))
                        .filter(|rest| rest.len() == 1)
                        .unwrap_or(&lower);
                    return if bare.len() == 1 {
                        bare.to_owned()
                    } else {
                        // Function keys and anything else keep their spelling (`F8`).
                        key.to_owned()
                    };
                }
            };
            keysym.to_owned()
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::portal_trigger;

    #[test]
    fn default_shortcut_maps_to_portal_trigger() {
        assert_eq!(
            portal_trigger(velt_core::config::DEFAULT_SHORTCUT),
            "CTRL+SHIFT+space"
        );
    }

    #[test]
    fn recorded_shortcuts_map_to_keysyms() {
        assert_eq!(portal_trigger("Ctrl+Alt+Space"), "CTRL+ALT+space");
        assert_eq!(portal_trigger("Super+K"), "LOGO+k");
        assert_eq!(portal_trigger("Ctrl+Shift+KeyK"), "CTRL+SHIFT+k");
        assert_eq!(portal_trigger("Alt+Digit1"), "ALT+1");
        assert_eq!(portal_trigger("Alt+F2"), "ALT+F2");
        assert_eq!(portal_trigger("Ctrl+Comma"), "CTRL+comma");
        assert_eq!(portal_trigger("Ctrl+Shift+ArrowUp"), "CTRL+SHIFT+Up");
        assert_eq!(portal_trigger("Super+Enter"), "LOGO+Return");
        assert_eq!(portal_trigger("CommandOrControl+Backquote"), "CTRL+grave");
    }
}
