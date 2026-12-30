//! StatusNotifierItem uses D-Bus directly.
use crate::{identity, instance::Launch};
use async_channel::{Receiver, Sender};
use ksni::{Icon, MenuItem, ToolTip, Tray, TrayMethods, menu::StandardItem};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use velt_core::{
    locale::{Language, Message},
    session::Assistant,
};
use velt_desktop::{
    audio::AudioService,
    updater::{TrayUpdateState, UpdaterService},
};

#[derive(Clone, PartialEq)]
struct Status {
    language: Language,
    microphone: bool,
    update: TrayUpdateState,
}

struct Item {
    status: Status,
    icon: Icon,
    launch: crate::instance::Launcher,
    active: Arc<AtomicBool>,
    refresh: Sender<()>,
}

impl Item {
    fn action(&self, label: String, mode: Launch) -> MenuItem<Self> {
        StandardItem {
            label,
            activate: Box::new(move |tray: &mut Self, _| {
                let _ = tray.launch.try_send(mode);
            }),
            ..Default::default()
        }
        .into()
    }
    fn active(&self, status: bool) {
        self.active.store(status, Ordering::Release);
        let _ = self.refresh.try_send(());
    }
}

impl Tray for Item {
    fn id(&self) -> String {
        identity::command().into()
    }
    fn title(&self) -> String {
        if self.status.microphone {
            format!(
                "{} · {}",
                identity::title(),
                self.status.language.text("voice.state_listening")
            )
        } else {
            identity::title().into()
        }
    }
    fn activate(&mut self, _: i32, _: i32, token: Option<String>) {
        self.launch.activate(Launch::Panel, token);
    }
    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![self.icon.clone()]
    }
    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.title(),
            ..Default::default()
        }
    }
    fn tray_available(&self) {
        self.active(true)
    }
    fn tray_unavailable(&self, _: ksni::Error) -> bool {
        self.active(false);
        true
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let lang = self.status.language;
        let mut items = vec![
            self.action(
                identity::menu_label(lang.text("native.open")),
                Launch::Panel,
            ),
            if self.status.microphone {
                self.action(lang.text("native.stop_mic").into(), Launch::StopMic)
            } else {
                self.action(lang.text("voice.call_start").into(), Launch::Call)
            },
            self.action(lang.text("app.settings").into(), Launch::Settings),
        ];
        let update = match &self.status.update {
            TrayUpdateState::Available(v) => Message::new("native.update_available")
                .with("version", v)
                .render(lang),
            TrayUpdateState::ReadyToRestart(v) => Message::new("native.update_restart")
                .with("version", v)
                .render(lang),
            TrayUpdateState::None => lang.text("update.section").into(),
        };
        items.push(self.action(update, Launch::Updates));
        items.push(MenuItem::Separator);
        items.push(self.action(identity::menu_label(lang.text("native.quit")), Launch::Quit));
        items
    }
}

pub async fn run(
    assistant: Arc<Assistant>,
    audio: Arc<AudioService>,
    updates: Arc<UpdaterService>,
    launch: crate::instance::Launcher,
    changes: Receiver<()>,
    active: Arc<AtomicBool>,
    refresh: Sender<()>,
) {
    let status = || Status {
        language: assistant.config.language(),
        microphone: audio.is_mic_active(),
        update: updates.tray_state(),
    };
    let image = image::load_from_memory(include_bytes!("../../assets/icons/icon.png"))
        .expect("included Velt icon")
        .thumbnail(48, 48)
        .into_rgba8();
    // SNI encodes ARGB32 in network byte order.
    let icon = Icon {
        width: image.width() as i32,
        height: image.height() as i32,
        data: image
            .pixels()
            .flat_map(|p| [p[3], p[0], p[1], p[2]])
            .collect(),
    };
    let item = Item {
        status: status(),
        icon,
        launch,
        active,
        refresh,
    };
    // These actions don't consume XDG activation tokens. Waiting for one on
    // each click also delays Stop microphone on hosts that send no token.
    let Ok(tray) = item
        .assume_sni_available(true)
        .xdg_token_timeout(std::time::Duration::ZERO)
        .spawn()
        .await
    else {
        eprintln!(
            "StatusNotifierItem unavailable. Use {} --show.",
            identity::command()
        );
        return;
    };
    while changes.recv().await.is_ok() {
        let next = status();
        if tray.update(move |tray| tray.status = next).await.is_none() {
            break;
        }
    }
    tray.shutdown().await;
}
