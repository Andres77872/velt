//! Process-owned services outlive panel surfaces. Only the main thread owns GPUI entities.
use crate::{instance::Launch, shortcuts::Shortcuts, storage::Storage, tray};
use async_channel::Sender;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::runtime::Runtime;
use velt_core::{
    audio::{DictationResult, VoiceEvent},
    locale::Message,
    session::{Assistant, Event},
    update::{InstallKind, UpdateCapability},
};
use velt_desktop::{
    LevelSink, VoiceHost,
    audio::AudioService,
    updater::{Client, DetectedInstall, UpdateEvents, UpdaterService},
};

/// Meter updates are latest-value only. End-of-dictation events must survive a
/// Wayland surface closing and reopening, even when hidden capture is enabled.
#[derive(Default)]
pub struct VoiceUi {
    pub meter: [u8; 12],
    pub caption: String,
    pub dictated: Option<DictationResult>,
    pub notice: Option<Message>,
    pub mic_test: bool,
}

pub struct Engine {
    pub assistant: Arc<Assistant>,
    pub audio: Arc<AudioService>,
    pub host: VoiceHost,
    pub levels: LevelSink,
    pub voice: Arc<Mutex<VoiceUi>>,
    pub updates: Arc<UpdaterService>,
    pub update_events: UpdateEvents,
    pub launch: Sender<Launch>,
    pub shortcuts: Shortcuts,
    pub tray_active: Arc<AtomicBool>,
    tray_refresh: Sender<()>,
    visible: Arc<AtomicBool>,
    dismiss: Sender<()>,
    pub runtime: Runtime,
    pub refresh: Sender<()>,
    pub chat_dirty: Arc<AtomicBool>,
}

impl Engine {
    pub fn open(
        refresh: Sender<()>,
        launch: Sender<Launch>,
        _cx: &mut gpui_kit::App,
    ) -> anyhow::Result<Self> {
        let storage = Storage::open()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let (tray_refresh, tray_changes) = async_channel::bounded(1);
        let (finished, notices) = async_channel::bounded(1);
        let visible = Arc::new(AtomicBool::new(false));
        let wake = refresh.clone();
        let last = Mutex::new(String::new());
        let chat_dirty = Arc::new(AtomicBool::new(false));
        let changed = chat_dirty.clone();
        let dismiss = finished.clone();
        let shown = visible.clone();
        let assistant = Arc::new(Assistant::with_commands(
            storage.config,
            storage.skills,
            storage.commands,
            storage.usage,
            move |event| {
                changed.store(true, Ordering::Release);
                if let Event::Snapshot { snapshot } = &event
                    && let Some(turn) = snapshot.turns.last()
                    && turn.state == "complete"
                    && !turn.voice_mode
                    && !turn.answer.trim().is_empty()
                {
                    let mut id = last.lock().unwrap();
                    if *id != turn.id {
                        id.clone_from(&turn.id);
                        if !shown.load(Ordering::Acquire) {
                            let _ = finished.try_send(());
                        }
                    }
                }
                let _ = wake.try_send(());
            },
        )?);
        let owner = Arc::downgrade(&assistant);
        let shown = visible.clone();
        runtime.spawn(async move {
            #[cfg(target_os = "linux")]
            let mut notice: Option<notify_rust::NotificationHandle> = None;
            while notices.recv().await.is_ok() {
                #[cfg(target_os = "linux")]
                if let Some(previous) = notice.take() {
                    previous.close_async().await;
                }
                let Some(app) = owner.upgrade() else { break };
                if !shown.load(Ordering::Acquire) && app.config.notify_when_hidden() {
                    let message = app.config.language().text("native.notify_done");
                    #[cfg(target_os = "linux")]
                    {
                        notice = notify_rust::Notification::new()
                            .summary("Velt · GPUI")
                            .body(message)
                            .show_async()
                            .await
                            .ok();
                    }
                    #[cfg(not(target_os = "linux"))]
                    let _ = tokio::task::spawn_blocking(move || hidden_notification(message)).await;
                }
            }
        });
        let audio = Arc::new(AudioService::new(assistant.clone())?);
        let voice = Arc::new(Mutex::new(VoiceUi::default()));
        let state = voice.clone();
        let events = refresh.clone();
        let tray = tray_refresh.clone();
        let host = VoiceHost::new(
            runtime.handle().clone(),
            move |event| {
                let mut state = state.lock().unwrap();
                match event {
                    VoiceEvent::State { snapshot } => {
                        if snapshot.mode != velt_core::audio::VoiceMode::Call {
                            state.caption.clear();
                        }
                        if !snapshot.mic_active {
                            state.meter = [0; 12];
                        }
                        if let Some(error) = snapshot.error {
                            state.notice = Some(error);
                        }
                    }
                    VoiceEvent::LiveCaption { text, is_final } => {
                        state.caption = if is_final { String::new() } else { text }
                    }
                    VoiceEvent::DictationComplete { text, auto_send } => {
                        state.dictated = Some(DictationResult {
                            text,
                            auto_send,
                            cancelled: false,
                        });
                    }
                    VoiceEvent::DictationCancelled { reason } => state.notice = reason,
                    VoiceEvent::MicTestEnded { error } => {
                        state.mic_test = false;
                        state.meter = [0; 12];
                        state.notice = error;
                    }
                }
                let _ = events.try_send(());
            },
            move || {
                let _ = tray.try_send(());
            },
        );
        let state = voice.clone();
        let wake = refresh.clone();
        let levels: LevelSink = Arc::new(move |frame| {
            state.lock().unwrap().meter = frame;
            let _ = wake.try_send(());
            !wake.is_closed()
        });
        let updates = UpdaterService::new(
            env!("VELT_GPUI_VERSION").into(),
            Client::Gpui,
            installation(),
            assistant.clone(),
        );
        let tray = tray_refresh.clone();
        let wake = refresh.clone();
        let update_events: UpdateEvents = Arc::new(move |_| {
            let _ = wake.try_send(());
            let _ = tray.try_send(());
        });
        updates.start_background(runtime.handle(), update_events.clone());
        let tray_active = Arc::new(AtomicBool::new(false));
        let tray_task = tray::run(
            assistant.clone(),
            audio.clone(),
            updates.clone(),
            launch.clone(),
            tray_changes,
            tray_active.clone(),
            refresh.clone(),
        );
        #[cfg(target_os = "linux")]
        runtime.spawn(tray_task);
        #[cfg(not(target_os = "linux"))]
        _cx.spawn(async move |_| tray_task.await).detach();
        let shortcuts = Shortcuts::new(
            &assistant.config.view(),
            runtime.handle(),
            launch.clone(),
            refresh.clone(),
        );
        Ok(Self {
            assistant,
            audio,
            host,
            levels,
            voice,
            updates,
            update_events,
            launch,
            shortcuts,
            tray_active,
            tray_refresh,
            visible,
            chat_dirty,
            dismiss,
            runtime,
            refresh,
        })
    }

    pub fn refresh_tray(&self) {
        let _ = self.tray_refresh.try_send(());
    }
    pub fn shown(&self) {
        self.visible.store(true, Ordering::Release);
        let _ = self.dismiss.try_send(());
    }
    pub fn hidden(&self) {
        self.visible.store(false, Ordering::Release);
        self.audio.on_panel_hidden(&self.host);
    }
    pub fn stop_audio(&self) {
        self.audio.shutdown(&self.host);
        self.refresh_tray();
    }
    pub fn shutdown(&self) {
        self.stop_audio();
        self.assistant.stop();
        self.updates.cancel_download();
    }
}

#[cfg(target_os = "linux")]
fn installation() -> DetectedInstall {
    use std::env;
    use velt_core::update::is_dir_writable;
    use velt_desktop::updater::UpdateTarget;
    // Cargo output must never be replaced by the updater. Only our own dedicated
    // installation, without symlinks or package manager ownership, may upgrade.
    let target = dirs::home_dir()
        .map(|home| home.join(".local/bin/velt-gpui"))
        .filter(|path| {
            cfg!(all(target_arch = "x86_64", not(debug_assertions)))
                && env::current_exe().ok().as_ref() == Some(path)
                && path.symlink_metadata().is_ok_and(|m| m.is_file())
                && path.parent().is_some_and(is_dir_writable)
        })
        .map(UpdateTarget::GpuiBinary);
    let (kind, capability, reason) = if target.is_some() {
        (
            InstallKind::LinuxQuickInstall,
            UpdateCapability::SelfUpdate,
            None,
        )
    } else if cfg!(debug_assertions) {
        (
            InstallKind::Development,
            UpdateCapability::DevDisabled,
            Some(Message::new("update.reason_dev")),
        )
    } else {
        (
            InstallKind::LinuxPortable,
            UpdateCapability::NotifyOnly,
            Some(Message::new("update.reason_portable")),
        )
    };
    DetectedInstall {
        kind,
        capability,
        reason,
        target,
        allow_manual_install_cmd: false,
        endpoint_override: None,
    }
}

#[cfg(not(target_os = "linux"))]
fn installation() -> DetectedInstall {
    // macOS app bundles and Windows ZIP installations are replaced by
    // the user, never by the Linux executable updater.
    let (kind, capability, reason) = if cfg!(debug_assertions) {
        (
            InstallKind::Development,
            UpdateCapability::DevDisabled,
            "update.reason_dev",
        )
    } else if cfg!(target_os = "macos") {
        (
            InstallKind::MacOsApp,
            UpdateCapability::NotifyOnly,
            "update.reason_portable",
        )
    } else {
        (
            InstallKind::WindowsPortable,
            UpdateCapability::NotifyOnly,
            "update.reason_portable",
        )
    };
    DetectedInstall {
        kind,
        capability,
        reason: Some(Message::new(reason)),
        target: None,
        allow_manual_install_cmd: false,
        endpoint_override: None,
    }
}

#[cfg(target_os = "windows")]
fn hidden_notification(message: &str) {
    let _ = notify_rust::Notification::new()
        .summary("Velt · GPUI")
        .body(message)
        .show();
}

#[cfg(target_os = "macos")]
fn hidden_notification(message: &str) {
    // UNUserNotificationCenter needs a running, signed .app bundle.
    if mac_usernotifications::check_bundle().is_ok()
        && matches!(mac_usernotifications::blocking::request_auth(), Ok(true))
    {
        let _ = mac_usernotifications::Notification::new()
            .title("Velt · GPUI")
            .message(message)
            .send_blocking();
    }
}
