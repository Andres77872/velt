use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=VELT_GPUI_VERSION");
    let version =
        env::var("VELT_GPUI_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").into());
    assert!(
        !version.is_empty()
            && version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
    );
    println!("cargo:rustc-env=VELT_GPUI_VERSION={version}");
    #[cfg(windows)]
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources(&version);
    }
    // xkbcommon's X11 bindings link by the development name. Some Linux desktops
    // have the ABI-compatible runtime but omit that symlink. Keep the fallback
    // local to this build and let the system linker choose the library directory.
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && !Command::new("pkg-config")
            .args(["--exists", "xkbcommon-x11"])
            .status()
            .is_ok_and(|s| s.success())
    {
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
        fs::write(
            out.join("libxkbcommon-x11.so"),
            "INPUT (libxkbcommon-x11.so.0)\n",
        )
        .unwrap();
        println!("cargo:rustc-link-search=native={}", out.display());
    }
}

#[cfg(windows)]
fn windows_resources(version: &str) {
    use tauri_winres::{VersionInfo, WindowsResource};

    println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
    let mut parts = version.split(['.', '-', '+']);
    let mut component = || u64::from(parts.next().unwrap().parse::<u16>().unwrap());
    let number = (component() << 48) | (component() << 32) | (component() << 16);
    WindowsResource::new()
        .set_icon("../src-tauri/icons/icon.ico")
        .set("ProductName", "Velt GPUI")
        .set("FileDescription", "Velt GPUI")
        .set("OriginalFilename", "velt-gpui.exe")
        .set("FileVersion", version)
        .set("ProductVersion", version)
        .set_version_info(VersionInfo::FILEVERSION, number)
        .set_version_info(VersionInfo::PRODUCTVERSION, number)
        .compile_for(&["velt-gpui"])
        .expect("embed Velt GPUI icon and version in the Windows executable");
}
