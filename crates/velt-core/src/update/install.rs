use super::manifest::sha256_hex;
use crate::{Error, Result};
use std::{fs, io::Write, path::Path, process::Command};

pub fn is_dir_writable(dir: &Path) -> bool {
    tempfile::NamedTempFile::new_in(dir).is_ok()
}

/// Accept only the dedicated Linux x86-64 executable, after checksum verification.
/// A source build, symlink, standard install or renamed package is never an update target.
pub fn install_gpui_bytes(target_path: &Path, bytes: &[u8]) -> Result<()> {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| Error::message("error.update_unsupported"))?;
    if !cfg!(all(target_os = "linux", target_arch = "x86_64"))
        || target_path != home.join(".local/bin/velt-gpui")
        || std::env::current_exe().ok().as_deref() != Some(target_path)
        || !bytes.starts_with(b"\x7fELF\x02\x01")
        || bytes.get(18..20) != Some(&[62, 0])
    {
        return Err(Error::message("error.update_unsupported"));
    }
    replace_executable(target_path, bytes)
}

pub fn install_appimage_bytes(target_path: &Path, bytes: &[u8]) -> Result<()> {
    replace_executable(target_path, bytes)
}

fn replace_executable(target_path: &Path, bytes: &[u8]) -> Result<()> {
    let meta =
        fs::symlink_metadata(target_path).map_err(|_| Error::message("error.update_install"))?;
    if !meta.file_type().is_file() {
        return Err(Error::message("error.update_install"));
    }
    let parent = target_path
        .parent()
        .ok_or_else(|| Error::message("error.update_install"))?;
    atomic_replace_executable(parent, target_path, bytes)
}

pub fn install_quick_archive_bytes(
    target_binary: &Path,
    xdg_data_home: &Path,
    version: &str,
    archive_bytes: &[u8],
) -> Result<()> {
    let bin_dir = target_binary
        .parent()
        .ok_or_else(|| Error::message("error.update_install"))?;
    if let Ok(meta) = fs::symlink_metadata(target_binary)
        && !meta.file_type().is_file()
    {
        return Err(Error::message("error.update_install"));
    }

    let work = tempfile::tempdir().map_err(|_| Error::message("error.update_install"))?;
    let archive_path = work.path().join("velt.tar.gz");
    fs::write(&archive_path, archive_bytes).map_err(|_| Error::message("error.update_install"))?;

    // Inspect archive entries before extracting to reject path traversal.
    // Run with `current_dir` and relative names so Windows `tar` never mistakes `C:\...` for a remote host.
    let listing = Command::new("tar")
        .current_dir(work.path())
        .arg("-tzf")
        .arg("velt.tar.gz")
        .output()
        .map_err(|_| Error::message("error.update_install"))?;
    if !listing.status.success() {
        return Err(Error::message("error.update_install"));
    }
    let list_text =
        String::from_utf8(listing.stdout).map_err(|_| Error::message("error.update_install"))?;
    for entry in list_text.lines() {
        if entry.starts_with('/') || entry.split('/').any(|segment| segment == "..") {
            return Err(Error::message("error.update_install"));
        }
    }

    let extract_dir = work.path().join("extract");
    fs::create_dir(&extract_dir).map_err(|_| Error::message("error.update_install"))?;
    let status = Command::new("tar")
        .current_dir(work.path())
        .arg("-xzf")
        .arg("velt.tar.gz")
        .arg("-C")
        .arg("extract")
        .status()
        .map_err(|_| Error::message("error.update_install"))?;
    if !status.success() {
        return Err(Error::message("error.update_install"));
    }

    let extracted_bin = find_extracted_binary(&extract_dir)
        .ok_or_else(|| Error::message("error.update_install"))?;
    let bin_bytes = fs::read(&extracted_bin).map_err(|_| Error::message("error.update_install"))?;
    if bin_bytes.is_empty() {
        return Err(Error::message("error.update_install"));
    }

    atomic_replace_executable(bin_dir, target_binary, &bin_bytes)?;

    // Keep install.sh version stamp and Linux desktop assets in sync (best effort).
    let bin_hash = sha256_hex(&bin_bytes);
    let stamp_dir = xdg_data_home.join("io.velt.desktop");
    if fs::create_dir_all(&stamp_dir).is_ok()
        && let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&stamp_dir)
        && writeln!(tmp, "{version} {bin_hash}").is_ok()
    {
        let _ = tmp.persist(stamp_dir.join(".installed-version"));
    }

    if let Some(stage_root) = extracted_bin.parent() {
        sync_linux_desktop_assets(stage_root, target_binary, xdg_data_home);
    }

    Ok(())
}

fn find_extracted_binary(extract_dir: &Path) -> Option<std::path::PathBuf> {
    let direct = extract_dir.join("velt");
    if fs::symlink_metadata(&direct)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
    {
        return Some(direct);
    }
    for entry in fs::read_dir(extract_dir).ok()?.flatten() {
        let candidate = entry.path().join("velt");
        if fs::symlink_metadata(&candidate)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
        {
            return Some(candidate);
        }
    }
    None
}

fn sync_linux_desktop_assets(stage_root: &Path, target_binary: &Path, xdg_data_home: &Path) {
    let desktop_src = stage_root.join("io.velt.desktop.desktop");
    if fs::symlink_metadata(&desktop_src)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
        && let Ok(raw) = fs::read_to_string(&desktop_src)
    {
        let apps_dir = xdg_data_home.join("applications");
        if fs::create_dir_all(&apps_dir).is_ok() {
            let exec_path = target_binary.display().to_string();
            let exec_line = if exec_path
                .chars()
                .any(|c| c.is_whitespace() || c == '"' || c == '\'' || c == '\\')
            {
                let escaped = exec_path.replace('\\', "\\\\").replace('"', "\\\"");
                format!("Exec=\"{escaped}\" --show")
            } else {
                format!("Exec={exec_path} --show")
            };
            let mut rendered = String::with_capacity(raw.len() + exec_line.len());
            for line in raw.lines() {
                if line.starts_with("Exec=") {
                    rendered.push_str(&exec_line);
                } else {
                    rendered.push_str(line);
                }
                rendered.push('\n');
            }
            if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&apps_dir)
                && tmp.write_all(rendered.as_bytes()).is_ok()
            {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = tmp
                        .as_file()
                        .set_permissions(fs::Permissions::from_mode(0o644));
                }
                let _ = tmp.persist(apps_dir.join("io.velt.desktop.desktop"));
            }
        }
    }

    let svg_src = stage_root.join("velt.svg");
    if fs::symlink_metadata(&svg_src)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
    {
        let dst_dir = xdg_data_home.join("icons/hicolor/scalable/apps");
        if fs::create_dir_all(&dst_dir).is_ok() {
            let _ = fs::copy(&svg_src, dst_dir.join("velt.svg"));
        }
    }

    let png_src = stage_root.join("velt.png");
    if fs::symlink_metadata(&png_src)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
    {
        let dst_dir = xdg_data_home.join("icons/hicolor/128x128/apps");
        if fs::create_dir_all(&dst_dir).is_ok() {
            let _ = fs::copy(&png_src, dst_dir.join("velt.png"));
        }
    }
}

fn atomic_replace_executable(parent: &Path, target: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| Error::message("error.update_install"))?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| Error::message("error.update_install"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))
            .map_err(|_| Error::message("error.update_install"))?;
    }
    tmp.persist(target)
        .map_err(|_| Error::message("error.update_install"))?;
    Ok(())
}
