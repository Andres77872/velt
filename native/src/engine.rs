//! Process-owned services outlive panel surfaces. Only the main thread owns GPUI entities.
use crate::{shortcuts::Shortcuts, storage::Storage, tray};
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
};
use velt_desktop::{
    LevelSink, VoiceHost,
    audio::AudioService,
    updater::{Client, UpdateEvents, UpdaterService},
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
    pub editors: std::cell::RefCell<crate::panel::Editors>,
    pub assistant: Arc<Assistant>,
    pub audio: Arc<AudioService>,
    pub host: VoiceHost,
    pub levels: LevelSink,
    pub voice: Arc<Mutex<VoiceUi>>,
    pub updates: Arc<UpdaterService>,
    pub update_events: UpdateEvents,
    pub launch: crate::instance::Launcher,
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
        portable: Option<&std::path::Path>,
        refresh: Sender<()>,
        launch: crate::instance::Launcher,
        _cx: &mut gpui_kit::App,
    ) -> anyhow::Result<Self> {
        let storage = Storage::open(portable)?;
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
        let reveal = launch.clone();
        runtime.spawn(async move {
            let mut notice = crate::notifications::Notice::default();
            while notices.recv().await.is_ok() {
                notice.dismiss().await;
                let Some(app) = owner.upgrade() else { break };
                if !shown.load(Ordering::Acquire) && app.config.notify_when_hidden() {
                    let message = app.config.language().text("native.notify_done");
                    notice.show(message, reveal.clone()).await;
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
            crate::identity::VERSION.into(),
            if crate::identity::compat() {
                Client::Gpui
            } else {
                Client::Standard
            },
            crate::installation::detect(portable.is_some()),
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
            editors: Default::default(),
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
