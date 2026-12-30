"""Build native Velt packages and verify a complete GitHub release."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import tarfile
from tempfile import TemporaryDirectory
import zipfile

from package_linux import package_linux

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "assets"
# Compatibility names are still consumed by installed updaters. Use the
# same executable as the standard package, with a different on-disk name.
FORMATS = {
    "linux_amd64":   {"velt": [".deb", ".AppImage", ".tar.gz"], "gpui": ["", ".tar.gz"]},
    "darwin_amd64":  {"velt": [".dmg", ".tar.gz"], "gpui": [".dmg", ".tar.gz"]},
    "darwin_arm64":  {"velt": [".dmg", ".tar.gz"], "gpui": [".dmg", ".tar.gz"]},
    "windows_amd64": {"velt": ["_setup.exe", "_portable.exe", ".zip"], "gpui": [".zip", ".exe"]},
}
BUNDLES = {
    "linux": {"deb", "appimage", "tar"},
    "darwin": {"app", "dmg", "tar"},
    "windows": {"nsis", "zip", "portable"},
}


def catalog(version):
    return {
        profile: {
            platform: [f"velt_{version}_{platform}{marker}{ext}" for ext in formats[profile]]
            for platform, formats in FORMATS.items()
        }
        for profile, marker in (("velt", ""), ("gpui", "_gpui"))
    }


def expected_files(version, platform):
    return [name for targets in catalog(version).values() for name in targets[platform]]


def check_version(binary, version, compat=False):
    if binary.suffix.lower() == ".exe":
        # GUI executables don't necessarily have a console. Check their PE resources.
        command = ('if ((Get-Item -LiteralPath $env:VELT_CHECK_EXE).VersionInfo.ProductVersion '
                   '-ne $env:VELT_CHECK_VERSION) { throw "Unexpected Velt product version" }')
        shell = shutil.which("pwsh") or "powershell"
        subprocess.run([shell, "-NoProfile", "-NonInteractive", "-Command", command], check=True,
                       env=dict(os.environ, VELT_CHECK_EXE=str(binary), VELT_CHECK_VERSION=version))
    else:
        result = subprocess.run([binary, "--version"], check=True, capture_output=True,
                                text=True, timeout=30)
        expected = f"velt-gpui {version}" if compat else f"velt v{version}"
        if result.stdout.strip() != expected:
            raise SystemExit(f"Unexpected version in {binary}, expected {expected}")


def mac_bundle(stage, binary, version, platform, compat, dmg):
    arch = "arm64" if platform == "darwin_arm64" else "x86_64"
    subprocess.run(["lipo", binary, "-verify_arch", arch], check=True)
    title, exe, app_id = (("Velt GPUI", "velt-gpui", "io.velt.gpui") if compat
                          else ("Velt", "velt", "io.velt.desktop"))
    bundle = stage / f"{title}.app"
    contents = bundle / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    (contents / "Resources").mkdir()
    shutil.copy2(binary, contents / "MacOS" / exe)
    shutil.copy2(ASSETS / "icons/icon.icns", contents / "Resources/icon.icns")
    info = plistlib.loads((ASSETS / "Info.plist").read_bytes())
    if not info.get("NSMicrophoneUsageDescription"):
        raise SystemExit("Missing microphone permission description")
    info.update(
        CFBundleName=title, CFBundleDisplayName=title,
        CFBundleIdentifier=app_id, CFBundleExecutable=exe,
        CFBundleIconFile="icon.icns", CFBundlePackageType="APPL",
        CFBundleVersion=version, CFBundleShortVersionString=version,
        CFBundleInfoDictionaryVersion="6.0", LSMinimumSystemVersion="13.0",
        LSApplicationCategoryType="public.app-category.utilities", NSHighResolutionCapable=True,
    )
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", "--entitlements",
                    ASSETS / "Entitlements.plist", bundle], check=True)
    subprocess.run(["codesign", "--verify", "--strict", bundle], check=True)
    check_version(contents / "MacOS" / exe, version, compat)
    if dmg:
        with TemporaryDirectory() as image:
            shutil.copytree(bundle, Path(image) / bundle.name)
            (Path(image) / "Applications").symlink_to("/Applications")
            subprocess.run(["hdiutil", "create", "-ov", "-volname", title, "-srcfolder",
                            image, "-format", "UDZO", dmg], check=True)
        subprocess.run(["hdiutil", "verify", dmg], check=True)
    return bundle


def windows_installer(binary, version, output):
    nsis = shutil.which("makensis")
    if not nsis:
        default = Path(os.environ.get("ProgramFiles(x86)", "C:/Program Files (x86)")) / "NSIS/makensis.exe"
        if not default.is_file():
            raise SystemExit("Install NSIS 3 and add makensis to PATH")
        nsis = default
    flag = "/" if os.name == "nt" else "-"
    defines = {"VERSION": version, "BINARY": binary, "OUTPUT": output, "ICON": ASSETS / "icons/icon.ico"}
    subprocess.run([nsis, f"{flag}V2", *(f"{flag}D{k}={v}" for k, v in defines.items()),
                    ASSETS / "windows/installer.nsi"], check=True)


def package_profile(args, compat, kinds):
    binary, version, platform = args.binary.resolve(), args.version, args.platform
    stem = f"velt_{version}_{platform}" + ("_gpui" if compat else "")
    out = args.out.resolve()

    def destination(kind, extension):
        folder = out / kind if args.local else out
        folder.mkdir(parents=True, exist_ok=True)
        return folder / (stem + extension)

    with TemporaryDirectory() as tmp:
        stage = Path(tmp) / stem
        stage.mkdir()
        for document in [ROOT / "README.md", ROOT / "native/fonts/OFL.txt", *ROOT.glob("LICENSE*")]:
            if document.is_file():
                shutil.copy2(document, stage)
        if platform == "windows_amd64":
            if compat:
                shutil.copy2(binary, destination("exe", ".exe"))
            elif "nsis" in kinds:
                windows_installer(binary, version, destination("nsis", "_setup.exe"))
            if "zip" in kinds:
                shutil.copy2(binary, stage / ("velt-gpui.exe" if compat else "velt.exe"))
                with zipfile.ZipFile(destination("zip", ".zip"), "w", zipfile.ZIP_DEFLATED) as archive:
                    for file in sorted(stage.iterdir()):
                        archive.write(file, f"{stem}/{file.name}")
            if not compat and "portable" in kinds:
                if args.portable is None or not args.portable.is_file():
                    raise SystemExit("Pass --portable with the dedicated --features portable build")
                check_version(args.portable.resolve(), version)
                if digest(binary) == digest(args.portable):
                    raise SystemExit("The portable and standard builds must be different")
                shutil.copy2(args.portable, destination("portable", "_portable.exe"))
        elif platform == "linux_amd64":
            if compat:
                shutil.copy2(binary, destination("binary", ""))
                shutil.copy2(binary, stage / "velt-gpui")
                check_version(stage / "velt-gpui", version, compat=True)
                shutil.copy2(ASSETS / "icons/icon.svg", stage / "io.velt.gpui.svg")
            else:
                for kind, ext in (("deb", ".deb"), ("appimage", ".AppImage"), ("rpm", ".rpm")):
                    if kind in kinds:
                        package_linux(binary, version, kind, destination(kind, ext))
                if "tar" in kinds:
                    shutil.copy2(binary, stage / "velt")
                    shutil.copy2(ASSETS / "linux/io.velt.desktop.desktop", stage)
                    for ext in ("svg", "png"):
                        shutil.copy2(ASSETS / f"icons/icon.{ext}", stage / f"velt.{ext}")
        else:
            dmg = destination("dmg", ".dmg") if "dmg" in kinds else None
            bundle = mac_bundle(stage, binary, version, platform, compat, dmg)
            if args.local:
                # ditto preserves the signed bundle's permissions and metadata.
                app = out / "macos" / bundle.name
                app.parent.mkdir(parents=True, exist_ok=True)
                if app.is_symlink() or (app.exists() and not (app / "Contents/MacOS/velt").is_file()):
                    raise SystemExit(f"Unexpected app destination: {app}")
                if app.exists():
                    shutil.rmtree(app)
                subprocess.run(["ditto", bundle, app], check=True)
                subprocess.run(["codesign", "--verify", "--strict", app], check=True)
        if "tar" in kinds:
            with tarfile.open(destination("tar", ".tar.gz"), "w:gz") as archive:
                archive.add(stage, arcname=stem)


def package(args):
    os_name = args.platform.split("_")[0]
    kinds = BUNDLES[os_name]
    if args.bundles != "all":
        if not args.local:
            raise SystemExit("Partial builds are only allowed with --local")
        kinds = set(args.bundles.split(","))
        allowed = BUNDLES[os_name] | ({"rpm"} if os_name == "linux" else set())
        if kinds - allowed:
            raise SystemExit(f"Unsupported bundles for {os_name}: {kinds - allowed}")
    check_version(args.binary.resolve(), args.version)
    package_profile(args, False, kinds)
    if not args.local:
        package_profile(args, True, kinds)
        check_files(args.out, expected_files(args.version, args.platform))


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def check_files(directory, expected):
    actual = {p.name for p in directory.iterdir()}
    if actual != set(expected):
        raise SystemExit(f"{directory}: missing {set(expected) - actual}, unexpected {actual - set(expected)}")
    for name in expected:
        path = directory / name
        if path.is_symlink() or not path.is_file() or not path.stat().st_size:
            raise SystemExit(f"Missing or empty file: {path}")
        gpui = "_gpui" in name
        exe = "velt-gpui" if gpui else "velt"
        if name.endswith(".tar.gz"):
            prefix = name.removesuffix(".tar.gz")
            app = "Velt GPUI.app" if gpui else "Velt.app"
            folder = f"{app}/Contents/MacOS/" if "_darwin_" in name else ""
            with tarfile.open(path, "r:gz") as archive:
                if folder:
                    with archive.extractfile(f"{prefix}/{app}/Contents/Info.plist") as stream:
                        info = plistlib.loads(stream.read())
                    bundle_id = "io.velt.gpui" if gpui else "io.velt.desktop"
                    if info.get("CFBundleIdentifier") != bundle_id or not info.get("NSMicrophoneUsageDescription"):
                        raise SystemExit(f"Wrong app ID or missing microphone permission in {path}")
                    if info.get("CFBundleShortVersionString") != name.split("_")[1]:
                        raise SystemExit(f"Unexpected app version in {path}")
                    if info.get("CFBundleExecutable") != exe:
                        raise SystemExit(f"Unexpected app executable in {path}")
                elif not gpui:
                    for asset in ("io.velt.desktop.desktop", "velt.svg", "velt.png"):
                        if not archive.getmember(f"{prefix}/{asset}").isfile():
                            raise SystemExit(f"Missing {asset} in {path}")
                entry = archive.getmember(f"{prefix}/{folder}{exe}")
                if not entry.isfile() or not entry.size or not entry.mode & 0o111:
                    raise SystemExit(f"No executable in {path}")
        if name.endswith(".zip"):
            with zipfile.ZipFile(path) as archive:
                entry = archive.getinfo(f"{path.stem}/{exe}.exe")
                if not entry.file_size or archive.testzip() is not None:
                    raise SystemExit(f"Invalid archive: {path}")


def assemble(args):
    assets = catalog(args.version)
    directories = {f"release-{platform}": expected_files(args.version, platform) for platform in FORMATS}
    if {p.name for p in args.artifacts.iterdir()} != set(directories):
        raise SystemExit("Expected a complete artifact for each target")
    for folder, names in directories.items():
        check_files(args.artifacts / folder, names)
    out = args.out
    out.mkdir(parents=True, exist_ok=False)
    checksums = []
    for path in sorted(args.artifacts.glob("*/*"), key=lambda p: p.name):
        if (out / path.name).exists():
            raise SystemExit(f"Duplicate filename: {path.name}")
        shutil.copy2(path, out)
        checksums.append(f"{digest(out / path.name)}  {path.name}\n")
    (out / f"velt_{args.version}_checksums.txt").write_text("".join(checksums), encoding="utf-8")
    tag = "v" + args.version
    metadata = {
        "version": args.version,
        "tag": tag,
        "pub_date": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "notes": "",
        "release_url": f"https://github.com/{args.repo}/releases/tag/{tag}",
        "gpui_linux_amd64": assets["gpui"]["linux_amd64"][0],
        "assets": assets,
    }
    (out / "latest.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("package")
    build.add_argument("--local", action="store_true", help="Write individual bundle directories")
    build.add_argument("--bundles", default="all")
    build.add_argument("--portable", type=Path)
    build.add_argument("--platform", choices=FORMATS, required=True)
    build.add_argument("--binary", type=Path, required=True)
    verify = commands.add_parser("assemble")
    verify.add_argument("--artifacts", type=Path, required=True)
    verify.add_argument("--repo", required=True)
    for command in (build, verify):
        command.add_argument("--version", required=True)
        command.add_argument("--out", type=Path, default=Path("release-assets"))
    args = parser.parse_args()
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", args.version):
        parser.error("version must be X.Y.Z")
    if args.command == "package":
        package(args)
    else:
        assemble(args)


if __name__ == "__main__":
    main()
