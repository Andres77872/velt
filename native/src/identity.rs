//! One renderer and executable. The name of the installed file selects the
//! profile so existing velt-gpui installations keep their separate settings.
use std::{path::Path, sync::LazyLock};

pub const STANDARD_ID: &str = "io.velt.desktop";
pub const COMPAT_ID: &str = "io.velt.gpui";
pub const VERSION: &str = env!("VELT_VERSION");

fn is_compat_binary(path: &Path) -> bool {
    let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    // The downloadable Linux executable has no extension and contains dots.
    name.eq_ignore_ascii_case("velt-gpui")
        || path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|file| {
                let file = file.to_ascii_lowercase();
                file.starts_with("velt_")
                    && (file.ends_with("_gpui") || file.ends_with("_gpui.exe"))
            })
}

pub fn compat() -> bool {
    static COMPAT: LazyLock<bool> =
        LazyLock::new(|| std::env::current_exe().is_ok_and(|path| is_compat_binary(&path)));
    *COMPAT
}

pub fn app_id() -> &'static str {
    if compat() { COMPAT_ID } else { STANDARD_ID }
}

pub fn command() -> &'static str {
    if compat() { "velt-gpui" } else { "velt" }
}

pub fn title() -> &'static str {
    if compat() { "Velt · GPUI" } else { "Velt" }
}

pub fn menu_label(label: &str) -> String {
    if compat() {
        format!("{label} · GPUI")
    } else {
        label.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installed_files_and_release_assets_keep_their_profile() {
        for path in [
            "velt",
            "velt.exe",
            "velt_0.1.1_windows_amd64_portable.exe",
            "Velt.app/Contents/MacOS/velt",
        ] {
            assert!(!is_compat_binary(Path::new(path)));
        }
        for path in [
            "velt-gpui",
            "velt-gpui.exe",
            "velt_0.1.1_linux_amd64_gpui",
            "velt_0.1.1_windows_amd64_gpui.exe",
            "Velt GPUI.app/Contents/MacOS/velt-gpui",
        ] {
            assert!(is_compat_binary(Path::new(path)));
        }
    }
}
