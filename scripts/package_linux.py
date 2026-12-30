"""Linux packages built directly from the workspace executable and desktop assets."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

ASSETS = Path(__file__).resolve().parents[1] / "assets"
# Refresh both digests against the upstream release assets when updating tools.
APPIMAGE_TOOLS = {
    "appimagetool": (
        "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage",
        "e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03",
    ),
    "runtime-x86_64": (
        "https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64",
        "617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46",
    ),
}


def appimage_tool(name):
    cache = Path(os.environ.get("VELT_APPIMAGE_TOOLS", ASSETS.parent / "target/appimage-tools"))
    cache.mkdir(parents=True, exist_ok=True)
    url, sha = APPIMAGE_TOOLS[name]
    path = cache.resolve() / name
    if not path.exists():
        with TemporaryDirectory(dir=cache) as build:
            download = Path(build) / name
            subprocess.run(["curl", "--proto", "=https", "-fsSL", "--retry", "3",
                            "-o", download, url], check=True)
            if hashlib.sha256(download.read_bytes()).hexdigest() != sha:
                raise SystemExit(f"Unexpected SHA-256 for {name}. Check the upstream release.")
            download.chmod(0o755)
            download.replace(path)
    if hashlib.sha256(path.read_bytes()).hexdigest() != sha:
        raise SystemExit(f"Unexpected SHA-256 for {path}")
    return path


def install_tree(root, binary):
    files = {
        "usr/bin/velt": binary,
        "usr/share/applications/velt.desktop": ASSETS / "linux/velt.desktop",
        "usr/share/applications/io.velt.desktop.desktop": ASSETS / "linux/io.velt.desktop.desktop",
        "usr/share/icons/hicolor/scalable/apps/velt.svg": ASSETS / "icons/icon.svg",
        "usr/share/icons/hicolor/128x128/apps/velt.png": ASSETS / "icons/icon.png",
    }
    for name, source in files.items():
        dest = root / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, dest)
        dest.chmod(0o755 if source == binary else 0o644)
    if shutil.which("desktop-file-validate"):
        subprocess.run(["desktop-file-validate", *sorted((root / "usr/share/applications").glob("*.desktop"))],
                       check=True)


def deb(root, version, output):
    control = root / "DEBIAN/control"
    control.parent.mkdir()
    control.write_text(f"""Package: velt
Version: {version}
Section: utils
Priority: optional
Architecture: amd64
Maintainer: Velt
Homepage: https://github.com/Andres77872/velt
Depends: libc6, libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libvulkan1, libpulse0, libfontconfig1
Recommends: xdg-desktop-portal, libwayland-client0
Description: Keyboard-first desktop assistant
 Short conversations, screenshots, voice, skills, and cited web answers.
""", encoding="utf-8")
    subprocess.run(["dpkg-deb", "--build", "--root-owner-group", root, output], check=True)
    subprocess.run(["dpkg-deb", "--info", output], check=True)


def appimage(root, version, output):
    # AppRun is the actual installed executable. APPDIR and APPIMAGE let the
    # updater distinguish the image file from the ephemeral mounted binary.
    (root / "AppRun").symlink_to("usr/bin/velt")
    (root / "velt.desktop").symlink_to("usr/share/applications/velt.desktop")
    (root / "velt.png").symlink_to("usr/share/icons/hicolor/128x128/apps/velt.png")
    (root / ".DirIcon").symlink_to("velt.png")
    env = dict(os.environ, APPIMAGE_EXTRACT_AND_RUN="1", ARCH="x86_64", VERSION=version)
    subprocess.run([appimage_tool("appimagetool"), "--runtime-file", appimage_tool("runtime-x86_64"),
                    "--no-appstream", root, output], env=env, check=True)
    output.chmod(0o755)
    result = subprocess.run([output.resolve(), "--version"], env=env, timeout=45, text=True,
                            stdout=subprocess.PIPE, check=True)
    if result.stdout.strip() != f"velt v{version}":
        raise SystemExit(f"Unexpected version in {output}")


def rpm(root, version, output):
    """Retain the optional local --bundles rpm target."""
    top = root.parent
    spec = top / "velt.spec"
    spec.write_text(f"""Name: velt
Version: {version}
Release: 1
Summary: Keyboard-first desktop assistant
License: Unknown
URL: https://github.com/Andres77872/velt
Requires: vulkan-loader, pulseaudio-libs, libxkbcommon-x11, fontconfig
%global debug_package %{{nil}}

%description
Short conversations, screenshots, voice, skills, and cited web answers.

%install
mkdir -p "%{{buildroot}}"
cp -a "%{{_topdir}}/app/usr" "%{{buildroot}}/"

%files
/usr/bin/velt
/usr/share/applications/*.desktop
/usr/share/icons/hicolor/scalable/apps/velt.svg
/usr/share/icons/hicolor/128x128/apps/velt.png
""", encoding="utf-8")
    subprocess.run(["rpmbuild", "--define", f"_topdir {top}", "--define", f"_tmppath {top}",
                    "--define", f"_dbpath {top}/rpmdb", "-bb", spec], check=True)
    package, = (top / "RPMS").glob("*/*.rpm")
    shutil.copyfile(package, output)


def package_linux(binary, version, kind, output):
    with TemporaryDirectory() as tmp:
        root = Path(tmp) / "app"
        install_tree(root, binary)
        {"deb": deb, "appimage": appimage, "rpm": rpm}[kind](root, version, output)
