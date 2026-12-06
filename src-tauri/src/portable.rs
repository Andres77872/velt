use std::{
    fs,
    path::{Path, PathBuf},
};
use tauri::utils::config::AppDirectoriesOverride;
use velt_core::update::is_dir_writable;

pub const DATA_DIR_NAME: &str = "velt-data";
pub const MARKER_FILE_NAME: &str = "velt.portable";

/// Determines whether Velt should store its config, skills, and WebView data next to the
/// executable inside `velt-data/`.
///
/// Portable mode is always enabled for binaries compiled with the `portable` Cargo feature
/// (the dedicated `*_portable.exe` release artifact) and can also be opted into at runtime via
/// `--portable` or a regular sibling `velt.portable` marker file.
pub fn should_enable(args: &[String], exe_dir: Option<&Path>, compiled_portable: bool) -> bool {
    if compiled_portable {
        return true;
    }
    if args.iter().skip(1).any(|arg| arg == "--portable") {
        return true;
    }
    exe_dir.is_some_and(|dir| {
        fs::symlink_metadata(dir.join(MARKER_FILE_NAME))
            .map(|meta| meta.file_type().is_file())
            .unwrap_or(false)
    })
}

/// Ensures `<exe_dir>/velt-data` is a writable real directory (never following a symlink) before
/// handing the override to Tauri so read-only locations fail with an actionable error.
pub fn prepare_data_dir(exe_dir: &Path) -> Result<PathBuf, String> {
    let data_dir = exe_dir.join(DATA_DIR_NAME);
    match fs::symlink_metadata(&data_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(format!(
                    "Portable data path \"{}\" must be a regular folder, not a file or symbolic link.",
                    data_dir.display()
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if let Err(create_err) = fs::create_dir(&data_dir) {
                if create_err.kind() == std::io::ErrorKind::AlreadyExists {
                    let is_real_dir = fs::symlink_metadata(&data_dir)
                        .map(|m| m.file_type().is_dir() && !m.file_type().is_symlink())
                        .unwrap_or(false);
                    if !is_real_dir {
                        return Err(format!(
                            "Portable data path \"{}\" must be a regular folder, not a file or symbolic link.",
                            data_dir.display()
                        ));
                    }
                } else {
                    return Err(format!(
                        "Velt portable mode could not create \"{}\". Move Velt to a writable folder (such as Desktop, Documents, or a writable USB drive) and try again.",
                        data_dir.display()
                    ));
                }
            }
        }
        Err(_) => {
            return Err(format!(
                "Velt portable mode could not inspect \"{}\". Move Velt to a writable folder and try again.",
                data_dir.display()
            ));
        }
    }

    if !is_dir_writable(&data_dir) {
        return Err(format!(
            "Velt portable mode cannot write to \"{}\". Move Velt to a writable folder (such as Desktop, Documents, or a writable USB drive) and try again.",
            data_dir.display()
        ));
    }

    Ok(data_dir)
}

fn current_binary_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(appimage) = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()) {
        return PathBuf::from(appimage).parent().map(Path::to_path_buf);
    }
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
}

/// Applies Tauri's `appDirectoriesOverride` when portable mode is active, redirecting
/// `app_config_dir` (`settings.json`), `app_local_data_dir` (`skills/`), and WebView2's
/// `EBWebView` user data folder into `<exe_dir>/velt-data`.
pub fn configure(
    context: &mut tauri::Context<tauri::Wry>,
    args: &[String],
) -> Result<bool, String> {
    let exe_dir = current_binary_dir();
    if !should_enable(args, exe_dir.as_deref(), cfg!(feature = "portable")) {
        return Ok(false);
    }
    let Some(exe_dir) = exe_dir else {
        return Err(
            "Velt portable mode could not determine the folder containing the executable."
                .to_owned(),
        );
    };
    prepare_data_dir(&exe_dir)?;
    context.config_mut().app.app_directories_override =
        Some(AppDirectoriesOverride::Root(PathBuf::from(DATA_DIR_NAME)));
    Ok(true)
}

/// Returns `true` when Tauri's Windows WebView2 runtime check failed (for which `tauri-runtime-wry`
/// already displays a native TaskDialog in release builds).
pub fn is_webview_runtime_missing(error: &tauri::Error) -> bool {
    error
        .to_string()
        .contains("Could not find the webview runtime")
}

/// Logs startup failures and, in Windows release GUI builds (where `stderr` is detached), shows a
/// native `MessageBoxW` so double-clicking the portable `.exe` never fails silently.
pub fn report_startup_error(message: &str) {
    eprintln!("Velt could not start: {message}");

    #[cfg(all(target_os = "windows", not(debug_assertions)))]
    {
        use windows::{
            Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
            core::PCWSTR,
        };

        let title: Vec<u16> = "Velt could not start"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let body: Vec<u16> = message
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let _ = MessageBoxW(
                None,
                PCWSTR(body.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "velt-portable-{label}-{}-{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn portable_activation_respects_feature_flag_cli_and_marker_file() {
        let dir = TempDirGuard::new("activate");
        let empty_args = vec!["velt.exe".to_owned()];

        assert!(should_enable(&empty_args, Some(dir.path()), true));
        assert!(!should_enable(&empty_args, Some(dir.path()), false));
        assert!(!should_enable(&empty_args, None, false));

        let cli_args = vec![
            "velt.exe".to_owned(),
            "--background".to_owned(),
            "--portable".to_owned(),
        ];
        assert!(should_enable(&cli_args, Some(dir.path()), false));

        // Directory named `velt.portable` does not activate portable mode; must be a regular file.
        let marker_path = dir.path().join(MARKER_FILE_NAME);
        fs::create_dir(&marker_path).unwrap();
        assert!(!should_enable(&empty_args, Some(dir.path()), false));
        fs::remove_dir(&marker_path).unwrap();

        fs::write(&marker_path, b"").unwrap();
        assert!(should_enable(&empty_args, Some(dir.path()), false));
    }

    #[test]
    fn prepare_data_dir_creates_writable_subfolder_and_rejects_file_or_symlink() {
        let dir = TempDirGuard::new("prepare");

        let created = prepare_data_dir(dir.path()).unwrap();
        assert_eq!(created, dir.path().join(DATA_DIR_NAME));
        assert!(created.is_dir());

        // Calling again when directory already exists succeeds.
        assert_eq!(prepare_data_dir(dir.path()).unwrap(), created);

        // Reject a regular file occupying `velt-data`.
        let file_dir = TempDirGuard::new("file-collision");
        fs::write(file_dir.path().join(DATA_DIR_NAME), b"not-a-dir").unwrap();
        let err = prepare_data_dir(file_dir.path()).unwrap_err();
        assert!(err.contains("regular folder"));

        // Reject a symlink occupying `velt-data` on Unix.
        #[cfg(unix)]
        {
            let link_dir = TempDirGuard::new("symlink");
            let target_dir = TempDirGuard::new("symlink-target");
            std::os::unix::fs::symlink(target_dir.path(), link_dir.path().join(DATA_DIR_NAME))
                .unwrap();
            let err = prepare_data_dir(link_dir.path()).unwrap_err();
            assert!(err.contains("symbolic link"));
        }
    }
}
