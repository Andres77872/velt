use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=VELT_VERSION");
    println!("cargo:rerun-if-env-changed=VELT_GPUI_VERSION");
    let version = env::var("VELT_VERSION")
        .or_else(|_| env::var("VELT_GPUI_VERSION"))
        .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").into());
    assert!(
        !version.is_empty()
            && version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
    );
    println!("cargo:rustc-env=VELT_VERSION={version}");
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

fn windows_resources(version: &str) {
    println!("cargo:rerun-if-changed=../assets/icons/icon.ico");
    let icon = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/icons/icon.ico");
    let components: Vec<u16> = version
        .split(['-', '+'])
        .next()
        .unwrap()
        .split('.')
        .map(|v| v.parse().expect("numeric Windows version"))
        .collect();
    let [major, minor, patch] = components[..] else {
        panic!("expected major.minor.patch")
    };
    let rc = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("velt.rc");
    let icon = icon.display().to_string().replace('\\', "/");
    fs::write(
        &rc,
        format!(
            r#"
#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "FileDescription", "Velt\0"
            VALUE "ProductName", "Velt\0"
            VALUE "OriginalFilename", "velt.exe\0"
            VALUE "ProductVersion", "{version}\0"
            VALUE "FileVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
        ),
    )
    .expect("write Windows resource");
    embed_resource::compile_for(&rc, ["velt"], embed_resource::NONE)
        .manifest_required()
        .expect("embed Velt version and application icon");
}
