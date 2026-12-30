//! AppKit and Win32 require tray/menu objects to live on the main event loop.
use crate::{identity, instance::Launch};
use async_channel::{Receiver, Sender};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tray_icon::{
    Icon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};
use velt_core::{locale::Message, session::Assistant};
use velt_desktop::{
    audio::AudioService,
    updater::{TrayUpdateState, UpdaterService},
};

pub async fn run(
    assistant: Arc<Assistant>,
    audio: Arc<AudioService>,
    updates: Arc<UpdaterService>,
    launch: crate::instance::Launcher,
    changes: Receiver<()>,
    active: Arc<AtomicBool>,
    refresh: Sender<()>,
) {
    let item = |id: &'static str| MenuItem::with_id(id, id, true, None);
    let open = item("open");
    let mic = item("mic");
    let settings = item("settings");
    let update = item("updates");
    let quit = item("quit");
    let build = || -> anyhow::Result<_> {
        let separator = PredefinedMenuItem::separator();
        let menu = Menu::with_items(&[&open, &mic, &settings, &update, &separator, &quit])?;
        let image = image::load_from_memory(include_bytes!("../../assets/icons/icon.png"))?
            .thumbnail(48, 48)
            .into_rgba8();
        let (width, height) = image.dimensions();
        let icon = Icon::from_rgba(image.into_raw(), width, height)?;
        Ok(TrayIconBuilder::new()
            .with_id(identity::command())
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(true)
            .build()?)
    };
    let tray = match build() {
        Ok(tray) => tray,
        Err(err) => {
            eprintln!("Could not start Velt tray: {err}");
            return;
        }
    };
    let input = audio.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let action = match event.id().as_ref() {
            "open" => Launch::Panel,
            "mic" if input.is_mic_active() => Launch::StopMic,
            "mic" => Launch::Call,
            "settings" => Launch::Settings,
            "updates" => Launch::Updates,
            "quit" => Launch::Quit,
            _ => return,
        };
        let _ = launch.try_send(action);
    }));
    active.store(true, Ordering::Release);
    let _ = refresh.try_send(());
    loop {
        let lang = assistant.config.language();
        let listening = audio.is_mic_active();
        open.set_text(identity::menu_label(lang.text("native.open")));
        mic.set_text(lang.text(if listening {
            "native.stop_mic"
        } else {
            "voice.call_start"
        }));
        settings.set_text(lang.text("app.settings"));
        quit.set_text(identity::menu_label(lang.text("native.quit")));
        update.set_text(match updates.tray_state() {
            TrayUpdateState::Available(v) => Message::new("native.update_available")
                .with("version", v)
                .render(lang),
            TrayUpdateState::ReadyToRestart(v) => Message::new("native.update_restart")
                .with("version", v)
                .render(lang),
            TrayUpdateState::None => lang.text("update.section").to_owned(),
        });
        let title = if listening {
            format!(
                "{} · {}",
                identity::title(),
                lang.text("voice.state_listening")
            )
        } else {
            identity::title().into()
        };
        let _ = tray.set_tooltip(Some(title));
        if changes.recv().await.is_err() {
            break;
        }
    }
    active.store(false, Ordering::Release);
}
