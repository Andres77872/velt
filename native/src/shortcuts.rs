use crate::instance::Launch;
use async_channel::Sender;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;
use velt_core::{Error, Result, config::SettingsView};
#[cfg(target_os = "linux")]
use velt_desktop::shortcuts::portal_trigger;

#[derive(Clone)]
struct Bindings {
    quick: String,
    call: String,
    #[cfg(target_os = "linux")]
    lang: velt_core::locale::Language,
}

impl Bindings {
    fn from(settings: &SettingsView) -> Self {
        Self {
            quick: settings.shortcut.clone(),
            call: settings.call_shortcut.clone(),
            #[cfg(target_os = "linux")]
            lang: settings.language,
        }
    }
    fn keys(&self) -> Result<Vec<(HotKey, Launch)>> {
        let mut keys = vec![];
        for (name, mode) in [(&self.quick, Launch::Quick), (&self.call, Launch::Call)] {
            if name.trim().is_empty() && mode == Launch::Call {
                continue;
            }
            let key: HotKey = name
                .parse()
                .map_err(|_| Error::message("shortcut.invalid"))?;
            if !name.contains('+') || keys.iter().any(|(other, _)| *other == key) {
                return Err(Error::message("shortcut.invalid"));
            }
            keys.push((key, mode));
        }
        Ok(keys)
    }
}

type Registered = Arc<Mutex<Vec<(HotKey, Launch)>>>;

pub struct Shortcuts {
    manager: Option<GlobalHotKeyManager>,
    keys: Registered,
    requested: RefCell<Bindings>,
    portal: Option<watch::Sender<Bindings>>,
    pub status: Arc<Mutex<(String, String)>>,
}

impl Shortcuts {
    pub fn new(
        settings: &SettingsView,
        runtime: &tokio::runtime::Handle,
        launch: crate::instance::Launcher,
        wake: Sender<()>,
    ) -> Self {
        let bindings = Bindings::from(settings);
        #[cfg(target_os = "linux")]
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        #[cfg(not(target_os = "linux"))]
        let _ = (runtime, wake);
        let keys: Registered = Default::default();
        let status = Arc::new(Mutex::new((String::new(), String::new())));
        #[cfg(target_os = "linux")]
        let (manager, portal) = if wayland {
            let (tx, rx) = watch::channel(bindings.clone());
            runtime.spawn(portal_loop(rx, launch, status.clone(), wake));
            (None, Some(tx))
        } else {
            (Self::desktop_manager(&keys, launch), None)
        };
        #[cfg(not(target_os = "linux"))]
        let (manager, portal) = (Self::desktop_manager(&keys, launch), None);
        let shortcuts = Self {
            manager,
            keys,
            requested: RefCell::new(bindings.clone()),
            portal,
            status,
        };
        if shortcuts.portal.is_none() && shortcuts.bind_desktop(&bindings).is_err() {
            *shortcuts.status.lock().unwrap() = (String::new(), String::new());
        }
        shortcuts
    }

    fn desktop_manager(
        keys: &Registered,
        launch: crate::instance::Launcher,
    ) -> Option<GlobalHotKeyManager> {
        let hotkeys = keys.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state == HotKeyState::Pressed
                && let Some((_, mode)) = hotkeys
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(k, _)| k.id() == event.id())
            {
                let _ = launch.try_send(*mode);
            }
        }));
        GlobalHotKeyManager::new().ok()
    }

    fn bind_desktop(&self, new: &Bindings) -> Result<()> {
        let manager = self
            .manager
            .as_ref()
            .ok_or_else(|| Error::message("shortcut.conflict"))?;
        let next = new.keys()?;
        let keys = self.keys.lock().unwrap().clone();
        let mut added = Vec::new();
        // Keep the working shortcut until its replacement has been registered.
        for (key, _) in &next {
            if keys.iter().any(|(k, _)| key == k) {
                continue;
            }
            if manager.register(*key).is_err() {
                let _ = manager.unregister_all(&added);
                return Err(Error::message("shortcut.conflict"));
            }
            added.push(*key);
        }
        for (key, _) in keys.iter() {
            if !next.iter().any(|(k, _)| k == key) {
                let _ = manager.unregister(*key);
            }
        }
        *self.keys.lock().unwrap() = next;
        *self.status.lock().unwrap() = (new.quick.clone(), new.call.clone());
        Ok(())
    }

    pub fn save(
        &self,
        config: &velt_core::config::Config,
        quick: String,
        call: String,
    ) -> Result<()> {
        let new = Bindings {
            quick: quick.trim().into(),
            call: call.trim().into(),
            #[cfg(target_os = "linux")]
            lang: config.language(),
        };
        new.keys()?;
        if self.portal.is_none() {
            self.bind_desktop(&new)?;
        }
        if let Err(e) = config.set_shortcuts(new.quick.clone(), Some(new.call.clone())) {
            if self.portal.is_none() {
                let _ = self.bind_desktop(&self.requested.borrow());
            }
            return Err(e);
        }
        if let Some(portal) = &self.portal {
            *self.status.lock().unwrap() = Default::default();
            portal.send_replace(new.clone());
        }
        self.requested.replace(new);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
async fn portal_loop(
    mut rx: watch::Receiver<Bindings>,
    tx: crate::instance::Launcher,
    status: Arc<Mutex<(String, String)>>,
    wake: Sender<()>,
) {
    use ashpd::desktop::{
        CreateSessionOptions,
        global_shortcuts::{GlobalShortcuts, NewShortcut},
    };
    use futures_util::StreamExt;
    if let Ok(id) = crate::identity::app_id().try_into() {
        let _ = ashpd::register_host_app(id).await;
    }
    loop {
        let request = rx.borrow_and_update().clone();
        let session = async {
            let service = GlobalShortcuts::new().await?;
            let session = service
                .create_session(CreateSessionOptions::default())
                .await?;
            Ok::<_, ashpd::Error>((service, session))
        }
        .await;
        let Ok((service, session)) = session else {
            *status.lock().unwrap() = Default::default();
            let _ = wake.try_send(());
            if rx.changed().await.is_err() {
                break;
            }
            continue;
        };
        let active = async {
            let quick = portal_trigger(&request.quick);
            let call = portal_trigger(&request.call);
            let mut buttons = vec![
                NewShortcut::new("quick", request.lang.text("native.open"))
                    .preferred_trigger(quick.as_str()),
            ];
            if !request.call.is_empty() {
                buttons.push(
                    NewShortcut::new("call", request.lang.text("voice.call_start"))
                        .preferred_trigger(call.as_str()),
                );
            }
            let bound = service
                .bind_shortcuts(&session, &buttons, None, Default::default())
                .await?
                .response()?;
            let trigger = |key: &str| {
                bound
                    .shortcuts()
                    .iter()
                    .find(|s| s.id() == key)
                    .map(|s| s.trigger_description().to_owned())
                    .unwrap_or_default()
            };
            let shortcuts = (trigger("quick"), trigger("call"));
            let call_enabled = !request.call.is_empty() && !shortcuts.1.is_empty();
            *status.lock().unwrap() = shortcuts;
            let _ = wake.try_send(());
            let path = serde_json::to_value(&session)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned));
            let mut events = std::pin::pin!(service.receive_activated().await?);
            while let Some(event) = events.next().await {
                if path.as_deref() != Some(event.session_handle().as_str()) {
                    continue;
                }
                let token = event
                    .options()
                    .get("activation_token")
                    .and_then(|v| v.downcast_ref::<ashpd::wire::Str>().ok())
                    .map(|s| s.as_str().to_owned());
                match event.shortcut_id() {
                    "quick" => {
                        tx.activate(Launch::Quick, token);
                    }
                    "call" if call_enabled => {
                        tx.activate(Launch::Call, token);
                    }
                    _ => {}
                }
            }
            Ok::<(), ashpd::Error>(())
        };
        let changed = tokio::select! {
            biased;
            result=rx.changed()=>Some(result),
            _=active=>None,
        };
        // Rebinding in the same process must release the old portal registration.
        let _ = session.close().await;
        *status.lock().unwrap() = Default::default();
        let _ = wake.try_send(());
        match changed {
            Some(Err(_)) => break,
            Some(Ok(())) => continue,
            None => {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        }
    }
}
