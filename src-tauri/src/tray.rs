use crate::{
    desktop,
    state::{Managed, ManagedAudio, ManagedUpdater},
    updater::TrayUpdateState,
};
use tauri::{
    AppHandle, Emitter, Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use velt_core::locale::{Language, Message};

fn tray_menu(
    app: &AppHandle,
    language: Language,
    update_state: &TrayUpdateState,
    mic_active: bool,
) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(
        app,
        "show",
        language.text("native.open"),
        true,
        None::<&str>,
    )?;
    let (action, label) = if mic_active {
        ("stop-mic", "native.stop_mic")
    } else {
        ("call", "voice.call_start")
    };
    let voice_action = MenuItem::with_id(app, action, language.text(label), true, None::<&str>)?;
    let update_item = match update_state {
        TrayUpdateState::None => None,
        TrayUpdateState::Available(version) => {
            let label = Message::new("native.update_available")
                .with("version", version)
                .render(language);
            Some(MenuItem::with_id(
                app,
                "update-view",
                label,
                true,
                None::<&str>,
            )?)
        }
        TrayUpdateState::ReadyToRestart(version) => {
            let label = Message::new("native.update_restart")
                .with("version", version)
                .render(language);
            Some(MenuItem::with_id(
                app,
                "update-restart",
                label,
                true,
                None::<&str>,
            )?)
        }
    };
    let quit = MenuItem::with_id(
        app,
        "quit",
        language.text("native.quit"),
        true,
        None::<&str>,
    )?;
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = vec![&open, &voice_action];
    if let Some(ref upd) = update_item {
        items.push(upd);
    }
    items.push(&quit);
    Menu::with_items(app, &items)
}

pub(crate) fn sync_tray_menu(handle: &AppHandle) {
    let Some(tray) = handle.tray_by_id("velt") else {
        return;
    };
    let language = handle.state::<Managed>().config.language();
    let update_state = handle.state::<ManagedUpdater>().tray_state();
    let mic_active = handle.state::<ManagedAudio>().is_mic_active();
    if let Ok(menu) = tray_menu(handle, language, &update_state, mic_active) {
        let _ = tray.set_menu(Some(menu));
    }
    let tooltip = if mic_active {
        format!("Velt · {}", language.text("voice.state_listening"))
    } else {
        "Velt".to_owned()
    };
    let _ = tray.set_tooltip(Some(tooltip));
}

pub(crate) fn init(app: &AppHandle, language: Language) -> tauri::Result<()> {
    let menu = tray_menu(app, language, &TrayUpdateState::None, false)?;
    let mut builder = TrayIconBuilder::with_id("velt")
        .menu(&menu)
        .tooltip("Velt")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => desktop::reveal(app, None, desktop::Opening::Panel),
            "call" => desktop::reveal(app, None, desktop::Opening::Call),
            "stop-mic" => {
                app.state::<ManagedAudio>()
                    .shutdown(&crate::voice::host(app));
                sync_tray_menu(app);
            }
            "update-view" => {
                desktop::reveal(app, None, desktop::Opening::Panel);
                let _ = app.emit_to("main", "open-settings-updates", ());
            }
            "update-restart" => {
                desktop::reveal(app, None, desktop::Opening::Panel);
                let _ = app.emit_to("main", "request-update-restart", ());
            }
            "quit" => {
                app.state::<ManagedAudio>()
                    .shutdown(&crate::voice::host(app));
                app.exit(0);
            }
            _ => {}
        });
    #[cfg(target_os = "windows")]
    {
        use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
        builder = builder
            .show_menu_on_left_click(false)
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    desktop::reveal(tray.app_handle(), None, desktop::Opening::Panel);
                }
            });
    }
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}
