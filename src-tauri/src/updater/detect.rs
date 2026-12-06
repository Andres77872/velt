use std::path::{Path, PathBuf};
use tauri::AppHandle;
use velt_core::{
    locale::Message,
    update::{InstallKind, UpdateCapability},
};

#[cfg_attr(any(debug_assertions, not(target_os = "linux")), allow(dead_code))]
#[derive(Clone)]
pub(super) enum UpdateTarget {
    AppImage(PathBuf),
    QuickInstall {
        binary: PathBuf,
        xdg_data_home: PathBuf,
    },
}

pub(super) struct DetectedInstall {
    pub(super) kind: InstallKind,
    pub(super) capability: UpdateCapability,
    pub(super) reason: Option<Message>,
    pub(super) target: Option<UpdateTarget>,
    pub(super) allow_manual_install_cmd: bool,
    pub(super) endpoint_override: Option<String>,
}

pub(super) fn detect_install(
    handle: &AppHandle,
    current_binary: Option<&Path>,
    portable_mode: bool,
) -> DetectedInstall {
    #[cfg(debug_assertions)]
    {
        let endpoint_override = std::env::var("VELT_UPDATE_ENDPOINT")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let (kind, capability, reason, allow_manual_install_cmd) = if endpoint_override.is_some() {
            #[cfg(target_os = "macos")]
            {
                (
                    InstallKind::MacOsApp,
                    UpdateCapability::NotifyOnly,
                    Some(Message::new("update.reason_unsigned_macos")),
                    true,
                )
            }
            #[cfg(target_os = "windows")]
            {
                (
                    if portable_mode {
                        InstallKind::WindowsPortable
                    } else {
                        InstallKind::WindowsNsis
                    },
                    UpdateCapability::NotifyOnly,
                    Some(Message::new("update.reason_unsigned_windows")),
                    false,
                )
            }
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            {
                (
                    InstallKind::Development,
                    UpdateCapability::NotifyOnly,
                    None,
                    false,
                )
            }
        } else {
            (
                InstallKind::Development,
                UpdateCapability::DevDisabled,
                Some(Message::new("update.reason_dev")),
                false,
            )
        };
        let _ = (handle, current_binary, portable_mode);
        DetectedInstall {
            kind,
            capability,
            reason,
            target: None,
            allow_manual_install_cmd,
            endpoint_override,
        }
    }

    #[cfg(not(debug_assertions))]
    {
        #[cfg(target_os = "linux")]
        {
            let _ = portable_mode;
            detect_linux_install(handle, current_binary)
        }
        #[cfg(target_os = "macos")]
        {
            let _ = (handle, portable_mode);
            detect_macos_install(current_binary)
        }
        #[cfg(target_os = "windows")]
        {
            let _ = handle;
            detect_windows_install(current_binary, portable_mode)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = (handle, current_binary, portable_mode);
            DetectedInstall {
                kind: InstallKind::Other,
                capability: UpdateCapability::NotifyOnly,
                reason: Some(Message::new("update.reason_portable")),
                target: None,
                allow_manual_install_cmd: false,
                endpoint_override: None,
            }
        }
    }
}

#[cfg(all(not(debug_assertions), target_os = "linux"))]
fn detect_linux_install(handle: &AppHandle, current_binary: Option<&Path>) -> DetectedInstall {
    use std::fs;
    use tauri::Manager;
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
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    classify_macos_path(&exe_str)
}

#[cfg(any(test, all(not(debug_assertions), target_os = "macos")))]
fn classify_macos_path(exe_str: &str) -> DetectedInstall {
    let reason_key = if exe_str.starts_with("/Volumes/") || exe_str.contains("/AppTranslocation/") {
        "update.reason_move_to_apps"
    } else {
        "update.reason_unsigned_macos"
    };
    DetectedInstall {
        kind: InstallKind::MacOsApp,
        capability: UpdateCapability::NotifyOnly,
        reason: Some(Message::new(reason_key)),
        target: None,
        allow_manual_install_cmd: true,
        endpoint_override: None,
    }
}

#[cfg(all(not(debug_assertions), target_os = "windows"))]
fn detect_windows_install(current_binary: Option<&Path>, portable_mode: bool) -> DetectedInstall {
    use std::fs;

    let exe = current_binary
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_exe().ok());
    let exe_dir = exe.as_deref().and_then(Path::parent);
    // Tauri's NSIS bundler writes `uninstall.exe` directly beside `velt.exe`.
    let has_uninstaller = exe_dir.is_some_and(|dir| dir.join("uninstall.exe").is_file());
    let is_quick_install = if let (Some(exe_path), Some(local_app_data)) =
        (&exe, std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
    {
        let quick_exe = local_app_data.join("Programs").join("Velt").join("velt.exe");
        let matches_canonical = fs::canonicalize(exe_path)
            .ok()
            .zip(fs::canonicalize(&quick_exe).ok())
            .is_some_and(|(a, b)| a == b);
        matches_canonical
            || exe_path
                .to_string_lossy()
                .eq_ignore_ascii_case(&quick_exe.to_string_lossy())
    } else {
        false
    };
    classify_windows_install(has_uninstaller, is_quick_install, portable_mode)
}

#[cfg(any(test, all(not(debug_assertions), target_os = "windows")))]
fn classify_windows_install(
    has_uninstaller: bool,
    is_quick_install: bool,
    portable_mode: bool,
) -> DetectedInstall {
    let (kind, allow_manual_install_cmd) = if portable_mode {
        (InstallKind::WindowsPortable, false)
    } else if has_uninstaller {
        (InstallKind::WindowsNsis, false)
    } else if is_quick_install {
        (InstallKind::WindowsQuickInstall, true)
    } else {
        (InstallKind::WindowsPortable, false)
    };
    DetectedInstall {
        kind,
        capability: UpdateCapability::NotifyOnly,
        reason: Some(Message::new("update.reason_unsigned_windows")),
        target: None,
        allow_manual_install_cmd,
        endpoint_override: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_installs_are_notify_only_and_classified_by_layout() {
        let nsis = classify_windows_install(true, false, false);
        assert_eq!(nsis.kind, InstallKind::WindowsNsis);
        assert_eq!(nsis.capability, UpdateCapability::NotifyOnly);
        assert_eq!(
            nsis.reason.as_ref().map(|m| m.key),
            Some("update.reason_unsigned_windows")
        );
        assert!(nsis.target.is_none());
        assert!(!nsis.allow_manual_install_cmd);

        // Uninstaller presence takes precedence even if installed into the quick-install directory.
        let nsis_in_quick_dir = classify_windows_install(true, true, false);
        assert_eq!(nsis_in_quick_dir.kind, InstallKind::WindowsNsis);
        assert!(!nsis_in_quick_dir.allow_manual_install_cmd);

        let quick = classify_windows_install(false, true, false);
        assert_eq!(quick.kind, InstallKind::WindowsQuickInstall);
        assert_eq!(quick.capability, UpdateCapability::NotifyOnly);
        assert_eq!(
            quick.reason.as_ref().map(|m| m.key),
            Some("update.reason_unsigned_windows")
        );
        assert!(quick.target.is_none());
        assert!(quick.allow_manual_install_cmd);

        let portable = classify_windows_install(false, false, false);
        assert_eq!(portable.kind, InstallKind::WindowsPortable);
        assert_eq!(portable.capability, UpdateCapability::NotifyOnly);
        assert_eq!(
            portable.reason.as_ref().map(|m| m.key),
            Some("update.reason_unsigned_windows")
        );
        assert!(portable.target.is_none());
        assert!(!portable.allow_manual_install_cmd);

        // Explicit portable mode takes precedence over layout heuristics.
        let explicit_portable = classify_windows_install(true, true, true);
        assert_eq!(explicit_portable.kind, InstallKind::WindowsPortable);
        assert_eq!(explicit_portable.capability, UpdateCapability::NotifyOnly);
        assert!(!explicit_portable.allow_manual_install_cmd);
    }

    #[test]
    fn macos_installs_are_always_notify_only_with_manual_command() {
        for path in [
            "/Applications/Velt.app/Contents/MacOS/velt",
            "/Users/alex/Applications/Velt.app/Contents/MacOS/velt",
            "",
        ] {
            let detected = classify_macos_path(path);
            assert_eq!(detected.kind, InstallKind::MacOsApp);
            assert_eq!(detected.capability, UpdateCapability::NotifyOnly);
            assert_eq!(
                detected.reason.as_ref().map(|m| m.key),
                Some("update.reason_unsigned_macos")
            );
            assert!(detected.target.is_none());
            assert!(detected.allow_manual_install_cmd);
        }

        for path in [
            "/Volumes/Velt/Velt.app/Contents/MacOS/velt",
            "/private/var/folders/xx/123/T/AppTranslocation/UUID/d/Velt.app/Contents/MacOS/velt",
        ] {
            let detected = classify_macos_path(path);
            assert_eq!(detected.kind, InstallKind::MacOsApp);
            assert_eq!(detected.capability, UpdateCapability::NotifyOnly);
            assert_eq!(
                detected.reason.as_ref().map(|m| m.key),
                Some("update.reason_move_to_apps")
            );
            assert!(detected.target.is_none());
            assert!(detected.allow_manual_install_cmd);
        }
    }
}
