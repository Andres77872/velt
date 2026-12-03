use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;
use velt_core::{
    Error, Result,
    locale::Message,
    session::Assistant,
    update::{
        AvailableUpdate, CHECK_INTERVAL_SECS, DownloadCancel, DownloadOutcome, INSTALL_COMMAND,
        InstallKind, LATEST_RELEASE_URL, UpdateCapability, UpdateClient, UpdateSnapshot,
        UpdateStatus, asset_download_url, checksums_filename, install_appimage_bytes,
        install_quick_archive_bytes, is_check_due, is_update_available, validate_release_url,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayUpdateState {
    None,
    Available(String),
    ReadyToRestart(String),
}

#[cfg_attr(any(debug_assertions, not(target_os = "linux")), allow(dead_code))]
#[derive(Clone)]
enum UpdateTarget {
    AppImage(PathBuf),
    QuickInstall {
        binary: PathBuf,
        xdg_data_home: PathBuf,
    },
}

struct DetectedInstall {
    kind: InstallKind,
    capability: UpdateCapability,
    reason: Option<Message>,
    target: Option<UpdateTarget>,
    allow_manual_install_cmd: bool,
    endpoint_override: Option<String>,
}

struct InnerState {
    state: UpdateStatus,
    last_checked_at: Option<u64>,
    cancel: Option<DownloadCancel>,
}

pub struct UpdaterService {
    current_version: String,
    detected: DetectedInstall,
    assistant: Arc<Assistant>,
    inner: Mutex<InnerState>,
    op_lock: tokio::sync::Mutex<()>,
}

impl UpdaterService {
    pub fn new(handle: &AppHandle, assistant: Arc<Assistant>) -> Arc<Self> {
        // Cache the starting binary path at startup before any in-place upgrade rename can occur.
        let current_binary = tauri::process::current_binary(&handle.env()).ok();
        let current_version = handle.package_info().version.to_string();
        let detected = detect_install(handle, current_binary.as_deref());
        let last_checked_at = assistant.config.update_settings().last_checked_at;

        Arc::new(Self {
            current_version,
            detected,
            assistant,
            inner: Mutex::new(InnerState {
                state: UpdateStatus::Idle,
                last_checked_at,
                cancel: None,
            }),
            op_lock: tokio::sync::Mutex::new(()),
        })
    }

    pub fn start_background(self: &Arc<Self>, handle: AppHandle) {
        if self.detected.capability == UpdateCapability::DevDisabled
            || self.detected.kind == InstallKind::Development
        {
            return;
        }
        let service = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(15)).await;
            service.maybe_background_check(&handle).await;

            let mut interval = tokio::time::interval(Duration::from_secs(6 * 60 * 60));
            interval.tick().await;
            loop {
                interval.tick().await;
                service.maybe_background_check(&handle).await;
            }
        });
    }

    async fn maybe_background_check(self: &Arc<Self>, handle: &AppHandle) {
        let settings = self.assistant.config.update_settings();
        if !settings.auto_check {
            return;
        }
        if !is_check_due(settings.last_checked_at, now_epoch(), CHECK_INTERVAL_SECS) {
            return;
        }
        let _ = self.check(handle, false).await;
    }

    pub fn snapshot(&self) -> UpdateSnapshot {
        let inner = self.inner.lock().unwrap();
        UpdateSnapshot {
            current_version: self.current_version.clone(),
            install_kind: self.detected.kind,
            capability: self.detected.capability,
            capability_reason: self.detected.reason.clone(),
            last_checked_at: inner.last_checked_at,
            state: inner.state.clone(),
        }
    }

    pub fn tray_state(&self) -> TrayUpdateState {
        let inner = self.inner.lock().unwrap();
        match &inner.state {
            UpdateStatus::ReadyToRestart { update } => {
                TrayUpdateState::ReadyToRestart(update.version.clone())
            }
            UpdateStatus::Available { update } if !update.skipped => {
                TrayUpdateState::Available(update.version.clone())
            }
            _ => TrayUpdateState::None,
        }
    }

    fn set_state(&self, handle: &AppHandle, state: UpdateStatus, last_checked_at: Option<u64>) {
        let snapshot = {
            let mut inner = self.inner.lock().unwrap();
            inner.state = state;
            if let Some(ts) = last_checked_at {
                inner.last_checked_at = Some(ts);
            }
            UpdateSnapshot {
                current_version: self.current_version.clone(),
                install_kind: self.detected.kind,
                capability: self.detected.capability,
                capability_reason: self.detected.reason.clone(),
                last_checked_at: inner.last_checked_at,
                state: inner.state.clone(),
            }
        };
        let _ = handle.emit_to("main", "update-state", &snapshot);
        crate::sync_tray_menu(handle);
    }

    pub fn sync_skipped(&self, handle: &AppHandle) {
        let skipped = self.assistant.config.update_settings().skipped_version;
        let snapshot = {
            let mut inner = self.inner.lock().unwrap();
            let mut changed = false;
            match &mut inner.state {
                UpdateStatus::Available { update } => {
                    let next_skip = skipped.as_deref() == Some(update.version.as_str());
                    if update.skipped != next_skip {
                        update.skipped = next_skip;
                        changed = true;
                    }
                }
                UpdateStatus::Error {
                    fallback_update: Some(update),
                    ..
                } => {
                    let next_skip = skipped.as_deref() == Some(update.version.as_str());
                    if update.skipped != next_skip {
                        update.skipped = next_skip;
                        changed = true;
                    }
                }
                _ => {}
            }
            if !changed {
                return;
            }
            UpdateSnapshot {
                current_version: self.current_version.clone(),
                install_kind: self.detected.kind,
                capability: self.detected.capability,
                capability_reason: self.detected.reason.clone(),
                last_checked_at: inner.last_checked_at,
                state: inner.state.clone(),
            }
        };
        let _ = handle.emit_to("main", "update-state", &snapshot);
        crate::sync_tray_menu(handle);
    }

    pub async fn check(&self, handle: &AppHandle, manual: bool) -> UpdateSnapshot {
        if self.detected.capability == UpdateCapability::DevDisabled {
            return self.snapshot();
        }
        let Ok(_guard) = self.op_lock.try_lock() else {
            return self.snapshot();
        };

        // Do not clobber an active download, install, or completed ReadyToRestart state.
        let previous = {
            let inner = self.inner.lock().unwrap();
            if matches!(
                inner.state,
                UpdateStatus::Downloading { .. }
                    | UpdateStatus::Installing { .. }
                    | UpdateStatus::ReadyToRestart { .. }
            ) {
                return self.snapshot();
            }
            inner.state.clone()
        };

        self.set_state(handle, UpdateStatus::Checking, None);

        let allow_local_http = self.detected.endpoint_override.is_some();
        let client = match UpdateClient::new(&self.current_version, allow_local_http) {
            Ok(client) => client,
            Err(err) => {
                self.finish_check_error(handle, manual, previous, err.0);
                return self.snapshot();
            }
        };

        match client
            .fetch_latest(self.detected.endpoint_override.as_deref())
            .await
        {
            Ok(manifest) => {
                let checked_at = now_epoch();
                let _ = self.assistant.config.record_update_check(checked_at);
                let remote_version = manifest.version.to_string();
                if is_update_available(&self.current_version, &remote_version) {
                    let skipped = self
                        .assistant
                        .config
                        .update_settings()
                        .skipped_version
                        .as_deref()
                        == Some(remote_version.as_str());
                    let manual_command = self.manual_command(&remote_version);
                    let update = AvailableUpdate {
                        version: remote_version,
                        pub_date: manifest.pub_date,
                        notes: manifest.notes,
                        release_url: manifest.release_url,
                        skipped,
                        manual_command,
                    };
                    self.set_state(
                        handle,
                        UpdateStatus::Available { update },
                        Some(checked_at),
                    );
                } else {
                    self.set_state(handle, UpdateStatus::UpToDate, Some(checked_at));
                }
            }
            Err(err) => {
                self.finish_check_error(handle, manual, previous, err.0);
            }
        }

        self.snapshot()
    }

    fn finish_check_error(
        &self,
        handle: &AppHandle,
        manual: bool,
        previous: UpdateStatus,
        message: Message,
    ) {
        if manual {
            let fallback_update = match previous {
                UpdateStatus::Available { update } => Some(update),
                UpdateStatus::Error {
                    fallback_update, ..
                } => fallback_update,
                _ => None,
            };
            self.set_state(
                handle,
                UpdateStatus::Error {
                    message,
                    retryable: true,
                    fallback_update,
                },
                None,
            );
        } else {
            let restored = match previous {
                UpdateStatus::Checking => UpdateStatus::Idle,
                other => other,
            };
            self.set_state(handle, restored, None);
        }
    }

    pub async fn install(&self, handle: &AppHandle) -> Result<UpdateSnapshot> {
        if self.detected.capability != UpdateCapability::SelfUpdate {
            return Err(Error::message("error.update_unsupported"));
        }
        let Some(target) = self.detected.target.clone() else {
            return Err(Error::message("error.update_unsupported"));
        };

        let Ok(_guard) = self.op_lock.try_lock() else {
            return Ok(self.snapshot());
        };

        let update = {
            let inner = self.inner.lock().unwrap();
            match &inner.state {
                UpdateStatus::Available { update } => update.clone(),
                UpdateStatus::Error {
                    fallback_update: Some(update),
                    ..
                } => update.clone(),
                UpdateStatus::ReadyToRestart { .. } => return Ok(self.snapshot()),
                _ => return Err(Error::message("error.update_unsupported")),
            }
        };

        let asset_name = match &target {
            UpdateTarget::AppImage(_) => {
                format!("velt_{}_linux_amd64.AppImage", update.version)
            }
            UpdateTarget::QuickInstall { .. } => {
                format!("velt_{}_linux_amd64.tar.gz", update.version)
            }
        };
        let Some(checksums_name) = checksums_filename(&update.version) else {
            return Err(Error::message("error.update_download"));
        };
        let (Some(download_url), Some(checksums_url)) = (
            asset_download_url(&update.version, &asset_name),
            asset_download_url(&update.version, &checksums_name),
        ) else {
            return Err(Error::message("error.update_download"));
        };

        let cancel = DownloadCancel::new();
        {
            let mut inner = self.inner.lock().unwrap();
            inner.cancel = Some(cancel.clone());
        }
        self.set_state(
            handle,
            UpdateStatus::Downloading {
                update: update.clone(),
                downloaded_bytes: 0,
                total_bytes: None,
            },
            None,
        );

        let client = match UpdateClient::new(&self.current_version, false) {
            Ok(client) => client,
            Err(err) => {
                self.clear_cancel();
                self.set_error(handle, err.0, Some(update));
                return Ok(self.snapshot());
            }
        };

        let expected_sha256 = match client.fetch_checksum(&checksums_url, &asset_name).await {
            Ok(hash) => hash,
            Err(err) => {
                self.clear_cancel();
                self.set_error(handle, err.0, Some(update));
                return Ok(self.snapshot());
            }
        };

        if cancel.is_cancelled() {
            self.clear_cancel();
            self.set_state(handle, UpdateStatus::Available { update }, None);
            return Ok(self.snapshot());
        }

        let progress_update = update.clone();
        let download_result = client
            .download_verified(&download_url, &expected_sha256, cancel.clone(), |done, total| {
                self.set_state(
                    handle,
                    UpdateStatus::Downloading {
                        update: progress_update.clone(),
                        downloaded_bytes: done,
                        total_bytes: total,
                    },
                    None,
                );
            })
            .await;

        self.clear_cancel();

        let payload = match download_result {
            Ok(DownloadOutcome::Complete(bytes)) => bytes,
            Ok(DownloadOutcome::Cancelled) => {
                self.set_state(handle, UpdateStatus::Available { update }, None);
                return Ok(self.snapshot());
            }
            Err(err) => {
                self.set_error(handle, err.0, Some(update));
                return Ok(self.snapshot());
            }
        };

        // Install phase is non-cancellable to prevent half-written executables.
        self.set_state(
            handle,
            UpdateStatus::Installing {
                update: update.clone(),
            },
            None,
        );

        let target_version = update.version.clone();
        let install_res = tauri::async_runtime::spawn_blocking(move || match target {
            UpdateTarget::AppImage(path) => install_appimage_bytes(&path, &payload),
            UpdateTarget::QuickInstall {
                binary,
                xdg_data_home,
            } => install_quick_archive_bytes(&binary, &xdg_data_home, &target_version, &payload),
        })
        .await
        .map_err(|_| Error::message("error.update_install"))
        .and_then(|res| res);

        match install_res {
            Ok(()) => {
                self.set_state(handle, UpdateStatus::ReadyToRestart { update }, None);
            }
            Err(err) => {
                self.set_error(handle, err.0, Some(update));
            }
        }

        Ok(self.snapshot())
    }

    pub fn cancel_download(&self) -> UpdateSnapshot {
        let inner = self.inner.lock().unwrap();
        if let Some(cancel) = &inner.cancel {
            cancel.cancel();
        }
        UpdateSnapshot {
            current_version: self.current_version.clone(),
            install_kind: self.detected.kind,
            capability: self.detected.capability,
            capability_reason: self.detected.reason.clone(),
            last_checked_at: inner.last_checked_at,
            state: inner.state.clone(),
        }
    }

    pub fn restart(&self, handle: &AppHandle) -> Result<()> {
        let ready = {
            let inner = self.inner.lock().unwrap();
            matches!(inner.state, UpdateStatus::ReadyToRestart { .. })
        };
        if !ready {
            return Err(Error::message("error.update_unsupported"));
        }
        let _ = self.assistant.stop();
        let restart_handle = handle.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            restart_handle.request_restart();
        });
        Ok(())
    }

    pub fn open_release_page(&self, handle: &AppHandle) -> Result<()> {
        let candidate = {
            let inner = self.inner.lock().unwrap();
            match &inner.state {
                UpdateStatus::Available { update }
                | UpdateStatus::Downloading { update, .. }
                | UpdateStatus::Installing { update }
                | UpdateStatus::ReadyToRestart { update } => Some(update.release_url.clone()),
                UpdateStatus::Error {
                    fallback_update: Some(update),
                    ..
                } => Some(update.release_url.clone()),
                _ => None,
            }
        };
        let url = candidate
            .as_deref()
            .and_then(validate_release_url)
            .map(|u| u.to_string())
            .unwrap_or_else(|| LATEST_RELEASE_URL.to_owned());
        handle
            .opener()
            .open_url(url, None::<&str>)
            .map_err(|_| Error::message("error.update_release_open"))
    }

    fn clear_cancel(&self) {
        self.inner.lock().unwrap().cancel = None;
    }

    fn set_error(&self, handle: &AppHandle, message: Message, fallback: Option<AvailableUpdate>) {
        self.set_state(
            handle,
            UpdateStatus::Error {
                message,
                retryable: true,
                fallback_update: fallback,
            },
            None,
        );
    }

    fn manual_command(&self, version: &str) -> Option<String> {
        match self.detected.kind {
            InstallKind::LinuxQuickInstall => Some(INSTALL_COMMAND.to_owned()),
            InstallKind::MacOsApp if self.detected.allow_manual_install_cmd => {
                Some(INSTALL_COMMAND.to_owned())
            }
            InstallKind::LinuxDeb => Some(format!("sudo apt install ./velt_{version}_linux_amd64.deb")),
            _ => None,
        }
    }
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn detect_install(handle: &AppHandle, current_binary: Option<&Path>) -> DetectedInstall {
    #[cfg(debug_assertions)]
    {
        let endpoint_override = std::env::var("VELT_UPDATE_ENDPOINT")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let (capability, reason) = if endpoint_override.is_some() {
            (UpdateCapability::NotifyOnly, None)
        } else {
            (
                UpdateCapability::DevDisabled,
                Some(Message::new("update.reason_dev")),
            )
        };
        let _ = (handle, current_binary);
        return DetectedInstall {
            kind: InstallKind::Development,
            capability,
            reason,
            target: None,
            allow_manual_install_cmd: false,
            endpoint_override,
        };
    }

    #[cfg(not(debug_assertions))]
    {
        #[cfg(target_os = "linux")]
        {
            return detect_linux_install(handle, current_binary);
        }
        #[cfg(target_os = "macos")]
        {
            let _ = handle;
            return detect_macos_install(current_binary);
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (handle, current_binary);
            return DetectedInstall {
                kind: InstallKind::Other,
                capability: UpdateCapability::NotifyOnly,
                reason: Some(Message::new("update.reason_portable")),
                target: None,
                allow_manual_install_cmd: false,
                endpoint_override: None,
            };
        }
    }
}

#[cfg(all(not(debug_assertions), target_os = "linux"))]
fn detect_linux_install(handle: &AppHandle, current_binary: Option<&Path>) -> DetectedInstall {
    use std::fs;
    use velt_core::update::is_dir_writable;

    if let Some(appimage_os) = handle.env().appimage.as_ref() {
        let path = PathBuf::from(appimage_os);
        let is_regular = fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false);
        let can_write = is_regular && path.parent().is_some_and(is_dir_writable);
        if cfg!(target_arch = "x86_64") && can_write {
            return DetectedInstall {
                kind: InstallKind::LinuxAppImage,
                capability: UpdateCapability::SelfUpdate,
                reason: None,
                target: Some(UpdateTarget::AppImage(path)),
                allow_manual_install_cmd: false,
                endpoint_override: None,
            };
        }
        let reason = if !cfg!(target_arch = "x86_64") {
            "update.reason_portable"
        } else {
            "update.reason_readonly"
        };
        return DetectedInstall {
            kind: InstallKind::LinuxAppImage,
            capability: UpdateCapability::NotifyOnly,
            reason: Some(Message::new(reason)),
            target: None,
            allow_manual_install_cmd: false,
            endpoint_override: None,
        };
    }

    let exe = current_binary
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_exe().ok());

    if let (Some(exe), Some(home)) = (&exe, std::env::var_os("HOME").map(PathBuf::from)) {
        let quick_bin = home.join(".local/bin/velt");
        let matches_quick = fs::canonicalize(exe)
            .ok()
            .zip(fs::canonicalize(&quick_bin).ok())
            .is_some_and(|(a, b)| a == b);
        if matches_quick {
            let is_regular = fs::symlink_metadata(&quick_bin)
                .map(|m| m.file_type().is_file())
                .unwrap_or(false);
            let can_write = is_regular && quick_bin.parent().is_some_and(is_dir_writable);
            if cfg!(target_arch = "x86_64") && can_write {
                let xdg_data_home = std::env::var_os("XDG_DATA_HOME")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".local/share"));
                return DetectedInstall {
                    kind: InstallKind::LinuxQuickInstall,
                    capability: UpdateCapability::SelfUpdate,
                    reason: None,
                    target: Some(UpdateTarget::QuickInstall {
                        binary: quick_bin,
                        xdg_data_home,
                    }),
                    allow_manual_install_cmd: true,
                    endpoint_override: None,
                };
            }
            let reason = if !cfg!(target_arch = "x86_64") {
                "update.reason_portable"
            } else {
                "update.reason_readonly"
            };
            return DetectedInstall {
                kind: InstallKind::LinuxQuickInstall,
                capability: UpdateCapability::NotifyOnly,
                reason: Some(Message::new(reason)),
                target: None,
                allow_manual_install_cmd: true,
                endpoint_override: None,
            };
        }
    }

    if let Some(exe) = &exe
        && (exe.starts_with("/usr/bin") || exe.starts_with("/usr/local/bin"))
    {
        return DetectedInstall {
            kind: InstallKind::LinuxDeb,
            capability: UpdateCapability::NotifyOnly,
            reason: Some(Message::new("update.reason_package")),
            target: None,
            allow_manual_install_cmd: false,
            endpoint_override: None,
        };
    }

    DetectedInstall {
        kind: InstallKind::LinuxPortable,
        capability: UpdateCapability::NotifyOnly,
        reason: Some(Message::new("update.reason_portable")),
        target: None,
        allow_manual_install_cmd: false,
        endpoint_override: None,
    }
}

#[cfg(all(not(debug_assertions), target_os = "macos"))]
fn detect_macos_install(current_binary: Option<&Path>) -> DetectedInstall {
    let exe_str = current_binary
        .map(|p| p.to_string_lossy().into_owned())
        .or_else(|| std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_default();
    if exe_str.starts_with("/Volumes/") || exe_str.contains("/AppTranslocation/") {
        return DetectedInstall {
            kind: InstallKind::MacOsApp,
            capability: UpdateCapability::NotifyOnly,
            reason: Some(Message::new("update.reason_move_to_apps")),
            target: None,
            allow_manual_install_cmd: false,
            endpoint_override: None,
        };
    }
    DetectedInstall {
        kind: InstallKind::MacOsApp,
        capability: UpdateCapability::NotifyOnly,
        reason: Some(Message::new("update.reason_unsigned_macos")),
        target: None,
        allow_manual_install_cmd: true,
        endpoint_override: None,
    }
}
