//! One outstanding answer notification. The text is generic, and activating
//! the notification reveals the existing session without sending a request.
use crate::{
    identity,
    instance::{Launch, Launcher},
};

#[derive(Default)]
pub struct Notice {
    #[cfg(target_os = "linux")]
    handle: Option<std::sync::Arc<notify_rust::NotificationHandle>>,
    #[cfg(target_os = "windows")]
    handle: Option<windows::UI::Notifications::ToastNotification>,
    #[cfg(target_os = "macos")]
    id: Option<String>,
    #[cfg(unix)]
    listener: Option<tokio::task::JoinHandle<()>>,
}

impl Notice {
    pub async fn dismiss(&mut self) {
        #[cfg(unix)]
        if let Some(task) = self.listener.take() {
            task.abort();
        }
        #[cfg(target_os = "linux")]
        if let Some(previous) = self.handle.take() {
            previous.close_async().await;
        }
        #[cfg(target_os = "macos")]
        if let Some(id) = self.id.take() {
            mac_usernotifications::close_delivered(&id).await;
        }
        #[cfg(windows)]
        if self.handle.take().is_some() {
            let _ = tokio::task::spawn_blocking(|| {
                winrt(|| {
                    use windows::{UI::Notifications::ToastNotificationManager, core::HSTRING};
                    ToastNotificationManager::History()?.RemoveGroupedTagWithId(
                        &HSTRING::from("answer"),
                        &HSTRING::from("veltnotices"),
                        &HSTRING::from(identity::app_id()),
                    )
                })
            })
            .await;
        }
    }

    #[cfg(target_os = "linux")]
    pub async fn show(&mut self, message: &'static str, launch: Launcher) {
        let Ok(handle) = notify_rust::Notification::new()
            .appname(identity::title())
            .summary(identity::title())
            .body(message)
            .action("default", identity::title())
            .show_async()
            .await
        else {
            return;
        };
        let handle = std::sync::Arc::new(handle);
        self.handle = Some(handle.clone());
        self.listener = Some(tokio::spawn(async move {
            handle
                .wait_for_action_async(move |response| {
                    if response.is_default_action() {
                        let _ = launch.try_send(Launch::Panel);
                    }
                })
                .await;
        }));
    }

    #[cfg(target_os = "macos")]
    pub async fn show(&mut self, message: &'static str, launch: Launcher) {
        use mac_usernotifications as mac;
        if mac::check_bundle().is_err() || !matches!(mac::request_auth().await, Ok(true)) {
            return;
        }
        let Ok(handle) = mac::Notification::new()
            .title(identity::title())
            .message(message)
            .send()
            .await
        else {
            return;
        };
        self.id = Some(handle.notification_id().to_owned());
        self.listener = Some(tokio::spawn(async move {
            if handle.response().await.is_ok_and(|r| r.is_default_action()) {
                let _ = launch.try_send(Launch::Panel);
            }
        }));
    }

    #[cfg(windows)]
    pub async fn show(&mut self, message: &'static str, launch: Launcher) {
        use windows::{
            Data::Xml::Dom::XmlDocument,
            Foundation::TypedEventHandler,
            UI::Notifications::{ToastNotification, ToastNotificationManager},
            core::{HSTRING, IInspectable},
        };
        self.handle = tokio::task::spawn_blocking(move || winrt(move || {
            let xml = XmlDocument::new()?;
            let message = message.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            xml.LoadXml(&HSTRING::from(format!(
                r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{message}</text></binding></visual></toast>"#,
                identity::title()
            )))?;
            let toast = ToastNotification::CreateToastNotification(&xml)?;
            toast.SetTag(&HSTRING::from("answer"))?;
            toast.SetGroup(&HSTRING::from("veltnotices"))?;
            toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
                let _ = launch.try_send(Launch::Panel);
                Ok(())
            }))?;
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(identity::app_id()))?
                .Show(&toast)?;
            Ok(toast)
        })).await.ok().flatten();
    }
}

#[cfg(windows)]
fn winrt<T>(run: impl FnOnce() -> windows::core::Result<T>) -> Option<T> {
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
    // Balance WinRT initialization on the same blocking worker.
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).ok()?;
    }
    let result = run();
    unsafe {
        RoUninitialize();
    }
    result.ok()
}
