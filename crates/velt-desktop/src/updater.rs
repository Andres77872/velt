use std::path::PathBuf;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use velt_core::{
    Error, Result,
    locale::Message,
    session::Assistant,
    update::{
        AvailableUpdate, CHECK_INTERVAL_SECS, DownloadCancel, DownloadOutcome, INSTALL_COMMAND,
        INSTALL_COMMAND_WINDOWS, InstallKind, LATEST_RELEASE_URL, UpdateCapability, UpdateClient,
        UpdateSnapshot, UpdateStatus, asset_download_url, checksums_filename,
        install_appimage_bytes, install_quick_archive_bytes, is_check_due, is_update_available,
        validate_release_url,
    },
};

#[derive(Clone)]
pub enum UpdateTarget {
    AppImage(PathBuf),
    GpuiBinary(PathBuf),
    QuickInstall {
        binary: PathBuf,
        xdg_data_home: PathBuf,
    },
}

pub struct DetectedInstall {
    pub kind: InstallKind,
    pub capability: UpdateCapability,
    pub reason: Option<Message>,
    pub target: Option<UpdateTarget>,
    pub allow_manual_install_cmd: bool,
    pub endpoint_override: Option<String>,
}

/// The standard package and compatibility download use separate archive layouts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Standard,
    Gpui,
}

pub type UpdateEvents = Arc<dyn Fn(UpdateSnapshot) + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayUpdateState {
    None,
    Available(String),
    ReadyToRestart(String),
}

struct InnerState {
    state: UpdateStatus,
    last_checked_at: Option<u64>,
    cancel: Option<DownloadCancel>,
}

pub struct UpdaterService {
    current_version: String,
    detected: DetectedInstall,
    client: Client,
    assistant: Arc<Assistant>,
    inner: Mutex<InnerState>,
    op_lock: tokio::sync::Mutex<()>,
}

impl UpdaterService {
    pub fn new(
        current_version: String,
        client: Client,
        detected: DetectedInstall,
        assistant: Arc<Assistant>,
    ) -> Arc<Self> {
        let last_checked_at = assistant.config.update_settings().last_checked_at;

        Arc::new(Self {
            current_version,
            detected,
            client,
            assistant,
            inner: Mutex::new(InnerState {
                state: UpdateStatus::Idle,
                last_checked_at,
                cancel: None,
            }),
            op_lock: tokio::sync::Mutex::new(()),
        })
    }

    pub fn start_background(
        self: &Arc<Self>,
        runtime: &tokio::runtime::Handle,
        handle: UpdateEvents,
    ) {
        if self.detected.capability == UpdateCapability::DevDisabled
            || self.detected.kind == InstallKind::Development
        {
            return;
        }
        let service = Arc::clone(self);
        runtime.spawn(async move {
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

    async fn maybe_background_check(self: &Arc<Self>, handle: &UpdateEvents) {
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

    fn set_state(&self, handle: &UpdateEvents, state: UpdateStatus, last_checked_at: Option<u64>) {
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
        handle(snapshot);
    }

    pub fn sync_skipped(&self, handle: &UpdateEvents) {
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
        handle(snapshot);
    }

    pub async fn check(&self, handle: &UpdateEvents, manual: bool) -> UpdateSnapshot {
        if self.detected.capability == UpdateCapability::DevDisabled {
            return self.snapshot();
        }
        let Ok(_guard) = self.op_lock.try_lock() else {
            return self.snapshot();
        };

        // Do not clobber an active download, install, or completed ReadyToRestart state.
        let previous = self.inner.lock().unwrap().state.clone();
        {
            if matches!(
                previous,
                UpdateStatus::Downloading { .. }
                    | UpdateStatus::Installing { .. }
                    | UpdateStatus::ReadyToRestart { .. }
            ) {
                return self.snapshot();
            }
        }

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
                let published = match self.client {
                    Client::Standard => standard_asset(&remote_version, self.detected.kind)
                        .is_some_and(|(platform, name)| {
                            manifest
                                .velt_assets
                                .get(platform)
                                .is_some_and(|files| files.contains(&name))
                        }),
                    Client::Gpui => gpui_asset(&remote_version).is_some_and(|(platform, name)| {
                        manifest
                            .gpui_assets
                            .get(platform)
                            .is_some_and(|files| files.contains(&name))
                    }),
                };
                if published && is_update_available(&self.current_version, &remote_version) {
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
                    self.set_state(handle, UpdateStatus::Available { update }, Some(checked_at));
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
        handle: &UpdateEvents,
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

    pub async fn install(&self, handle: &UpdateEvents) -> Result<UpdateSnapshot> {
        if self.detected.capability != UpdateCapability::SelfUpdate {
            return Err(Error::message("error.update_unsupported"));
        }
        let Some(target) = self.detected.target.clone() else {
            return Err(Error::message("error.update_unsupported"));
        };

        let Ok(_guard) = self.op_lock.try_lock() else {
            return Ok(self.snapshot());
        };

        let update = match self.snapshot().state {
            UpdateStatus::Available { update }
            | UpdateStatus::Error {
                fallback_update: Some(update),
                ..
            } => update,
            UpdateStatus::ReadyToRestart { .. } => return Ok(self.snapshot()),
            _ => return Err(Error::message("error.update_unsupported")),
        };
        if (self.client == Client::Gpui) != matches!(target, UpdateTarget::GpuiBinary(_)) {
            return Err(Error::message("error.update_unsupported"));
        }
        let asset_name = match &target {
            UpdateTarget::GpuiBinary(_) => gpui_asset(&update.version)
                .filter(|(platform, _)| *platform == "linux_amd64")
                .map(|(_, name)| name)
                .ok_or_else(|| Error::message("error.update_unsupported"))?,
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
            .download_verified(
                &download_url,
                &expected_sha256,
                cancel.clone(),
                |done, total| {
                    self.set_state(
                        handle,
                        UpdateStatus::Downloading {
                            update: progress_update.clone(),
                            downloaded_bytes: done,
                            total_bytes: total,
                        },
                        None,
                    );
                },
            )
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
        let install_res = tokio::task::spawn_blocking(move || match target {
            UpdateTarget::GpuiBinary(path) => {
                velt_core::update::install_gpui_bytes(&path, &payload)
            }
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

    pub fn prepare_restart(&self) -> Result<PathBuf> {
        let ready = {
            let inner = self.inner.lock().unwrap();
            matches!(inner.state, UpdateStatus::ReadyToRestart { .. })
        };
        if !ready {
            return Err(Error::message("error.update_unsupported"));
        }
        // Capture the installation path before exec. The previous executable may
        // already have been unlinked by the atomic update.
        let path = match self.detected.target.as_ref() {
            Some(UpdateTarget::AppImage(path) | UpdateTarget::GpuiBinary(path)) => path,
            Some(UpdateTarget::QuickInstall { binary, .. }) => binary,
            None => return Err(Error::message("error.update_unsupported")),
        };
        let _ = self.assistant.stop();
        Ok(path.clone())
    }

    pub fn download_url(&self, version: &str) -> Option<String> {
        let (_, name) = match self.client {
            Client::Gpui => gpui_asset(version),
            Client::Standard => standard_asset(version, self.detected.kind),
        }?;
        asset_download_url(version, &name)
    }

    pub fn release_url(&self) -> String {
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
        candidate
            .as_deref()
            .and_then(validate_release_url)
            .map(|u| u.to_string())
            .unwrap_or_else(|| LATEST_RELEASE_URL.to_owned())
    }

    fn clear_cancel(&self) {
        self.inner.lock().unwrap().cancel = None;
    }

    fn set_error(
        &self,
        handle: &UpdateEvents,
        message: Message,
        fallback: Option<AvailableUpdate>,
    ) {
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
        if self.client == Client::Gpui {
            return None;
        }
        match self.detected.kind {
            InstallKind::LinuxQuickInstall => Some(INSTALL_COMMAND.to_owned()),
            InstallKind::MacOsApp if self.detected.allow_manual_install_cmd => {
                Some(INSTALL_COMMAND.to_owned())
            }
            InstallKind::WindowsQuickInstall if self.detected.allow_manual_install_cmd => {
                Some(INSTALL_COMMAND_WINDOWS.to_owned())
            }
            InstallKind::LinuxDeb => {
                Some(format!("sudo apt install ./velt_{version}_linux_amd64.deb"))
            }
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

// Match the release catalog exactly. Never open a path or URL supplied by a manifest.
fn gpui_asset(version: &str) -> Option<(&'static str, String)> {
    gpui_asset_for(version, std::env::consts::OS, std::env::consts::ARCH)
}

fn gpui_asset_for(version: &str, os: &str, arch: &str) -> Option<(&'static str, String)> {
    let (platform, extension) = match (os, arch) {
        ("linux", "x86_64") => ("linux_amd64", ""),
        ("macos", "x86_64") => ("darwin_amd64", ".dmg"),
        ("macos", "aarch64") => ("darwin_arm64", ".dmg"),
        ("windows", "x86_64") => ("windows_amd64", ".zip"),
        _ => return None,
    };
    Some((
        platform,
        format!("velt_{version}_{platform}_gpui{extension}"),
    ))
}

fn standard_asset(version: &str, kind: InstallKind) -> Option<(&'static str, String)> {
    standard_asset_for(version, kind, std::env::consts::OS, std::env::consts::ARCH)
}

fn standard_asset_for(
    version: &str,
    kind: InstallKind,
    os: &str,
    arch: &str,
) -> Option<(&'static str, String)> {
    let (platform, _) = gpui_asset_for(version, os, arch)?;
    let extension = match kind {
        InstallKind::LinuxAppImage => ".AppImage",
        InstallKind::LinuxDeb => ".deb",
        InstallKind::MacOsApp => ".dmg",
        InstallKind::WindowsNsis => "_setup.exe",
        InstallKind::WindowsQuickInstall | InstallKind::WindowsZip => ".zip",
        InstallKind::WindowsPortable => "_portable.exe",
        _ => ".tar.gz",
    };
    Some((platform, format!("velt_{version}_{platform}{extension}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use velt_core::update::parse_latest_manifest;

    #[test]
    fn standard_download_keeps_the_installed_package_and_storage_mode() {
        // Exact public filenames from v0.1.12, under the native catalog's
        // assets.velt key. The archive and standalone EXE use different data directories.
        let manifest = parse_latest_manifest(br#"{"version":"0.1.12","assets":{"velt":{"linux_amd64":["velt_0.1.12_linux_amd64.deb","velt_0.1.12_linux_amd64.AppImage","velt_0.1.12_linux_amd64.tar.gz"],
            "darwin_amd64":["velt_0.1.12_darwin_amd64.dmg","velt_0.1.12_darwin_amd64.tar.gz"],
            "darwin_arm64":["velt_0.1.12_darwin_arm64.dmg","velt_0.1.12_darwin_arm64.tar.gz"],
            "windows_amd64":["velt_0.1.12_windows_amd64_setup.exe","velt_0.1.12_windows_amd64_portable.exe","velt_0.1.12_windows_amd64.zip"]}}}"#).unwrap();
        use InstallKind::*;
        for (os, arch, kind, slot) in [
            ("linux", "x86_64", LinuxDeb, 0),
            ("linux", "x86_64", LinuxAppImage, 1),
            ("linux", "x86_64", LinuxQuickInstall, 2),
            ("linux", "x86_64", LinuxPortable, 2),
            ("macos", "x86_64", MacOsApp, 0),
            ("macos", "aarch64", MacOsApp, 0),
            ("windows", "x86_64", WindowsNsis, 0),
            ("windows", "x86_64", WindowsPortable, 1),
            ("windows", "x86_64", WindowsZip, 2),
            ("windows", "x86_64", WindowsQuickInstall, 2),
        ] {
            let (platform, name) =
                standard_asset_for(&manifest.version.to_string(), kind, os, arch).unwrap();
            assert_eq!(name, manifest.velt_assets[platform][slot]);
        }
    }

    #[test]
    fn gpui_offers_only_its_own_release_for_the_current_platform() {
        // scripts/release-assets.py catalog for a desktop build, plus the
        // legacy Linux-only manifest accepted by the previous updater.
        let current = parse_latest_manifest(br#"{
            "version":"0.1.1",
            "assets":{
                "velt":{"linux_amd64":["velt_0.1.1_linux_amd64.tar.gz"]},
                "gpui":{
                    "linux_amd64":["velt_0.1.1_linux_amd64_gpui","velt_0.1.1_linux_amd64_gpui.tar.gz"],
                    "darwin_arm64":["velt_0.1.1_darwin_arm64_gpui.dmg","velt_0.1.1_darwin_arm64_gpui.tar.gz"],
                    "darwin_amd64":["velt_0.1.1_darwin_amd64_gpui.dmg","velt_0.1.1_darwin_amd64_gpui.tar.gz"],
                    "windows_amd64":["velt_0.1.1_windows_amd64_gpui.zip","velt_0.1.1_windows_amd64_gpui.exe"]
                }
            }
        }"#).unwrap();
        let legacy = parse_latest_manifest(
            br#"{"version":"0.1.1","gpui_linux_amd64":"velt_0.1.1_linux_amd64_gpui"}"#,
        )
        .unwrap();
        for (os, arch) in [
            ("linux", "x86_64"),
            ("macos", "aarch64"),
            ("macos", "x86_64"),
            ("windows", "x86_64"),
        ] {
            let (platform, name) = gpui_asset_for(&current.version.to_string(), os, arch).unwrap();
            assert_eq!(current.gpui_assets[platform][0], name);
            assert_eq!(
                legacy
                    .gpui_assets
                    .get(platform)
                    .is_some_and(|files| files.contains(&name)),
                os == "linux"
            );
        }
        assert!(gpui_asset_for("0.1.1", "linux", "aarch64").is_none());
    }
}
