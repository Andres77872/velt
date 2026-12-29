"""Package the GPUI client and verify the complete two-client GitHub release."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import tarfile
from tempfile import TemporaryDirectory
import zipfile

ROOT = Path(__file__).resolve().parents[1]
# The first GPUI file for each platform is the download offered in Settings.
FORMATS = {
    "linux_amd64":   {"tauri": [".deb", ".AppImage", ".tar.gz"], "gpui": ["", ".tar.gz"]},
    "darwin_amd64":  {"tauri": [".dmg", ".tar.gz"], "gpui": [".dmg", ".tar.gz"]},
    "darwin_arm64":  {"tauri": [".dmg", ".tar.gz"], "gpui": [".dmg", ".tar.gz"]},
    "windows_amd64": {"tauri": ["_setup.exe", "_portable.exe", ".zip"], "gpui": [".zip", ".exe"]},
}


def catalog(version):
    return {
        client: {
            platform: [f"velt_{version}_{platform}{marker}{ext}" for ext in formats[client]]
            for platform, formats in FORMATS.items()
        }
        for client, marker in (("gpui", "_gpui"), ("tauri", ""))
    }


def mac_bundle(stage, binary, version, platform, dmg):
    arch = "arm64" if platform == "darwin_arm64" else "x86_64"
    subprocess.run(["lipo", binary, "-verify_arch", arch], check=True)
    bundle = stage / "Velt GPUI.app"
    contents = bundle / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    (contents / "Resources").mkdir()
    shutil.copy2(binary, contents / "MacOS/velt-gpui")
    shutil.copy2(ROOT / "src-tauri/icons/icon.icns", contents / "Resources/icon.icns")
    info = plistlib.loads((ROOT / "src-tauri/Info.plist").read_bytes())
    if not info.get("NSMicrophoneUsageDescription"):
        raise SystemExit("Missing microphone permission description")
    info.update(
        CFBundleName="Velt GPUI", CFBundleDisplayName="Velt GPUI",
        CFBundleIdentifier="io.velt.gpui", CFBundleExecutable="velt-gpui",
        CFBundleIconFile="icon.icns", CFBundlePackageType="APPL",
        CFBundleVersion=version, CFBundleShortVersionString=version,
        CFBundleInfoDictionaryVersion="6.0", LSMinimumSystemVersion="13.0",
        NSHighResolutionCapable=True,
    )
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", "--entitlements",
                    ROOT / "src-tauri/Entitlements.plist", bundle], check=True)
    subprocess.run(["codesign", "--verify", "--strict", bundle], check=True)
    with TemporaryDirectory() as image:
        shutil.copytree(bundle, Path(image) / bundle.name)
        (Path(image) / "Applications").symlink_to("/Applications")
        subprocess.run(["hdiutil", "create", "-ov", "-volname", "Velt GPUI", "-srcfolder",
                        image, "-format", "UDZO", dmg], check=True)
    subprocess.run(["hdiutil", "verify", dmg], check=True)


def package_gpui(args):
    binary, version, platform = args.binary.resolve(), args.version, args.platform
    stem = f"velt_{version}_{platform}_gpui"
    out = args.out
    out.mkdir(parents=True, exist_ok=True)
    result = subprocess.run([binary, "--version"], check=True, capture_output=True,
                            text=True, timeout=30)
    # The Windows GUI subsystem has no console. The workflow checks the PE version resource.
    if platform != "windows_amd64" and result.stdout.strip() != f"velt-gpui {version}":
        raise SystemExit("Unexpected GPUI executable version")
    with TemporaryDirectory() as tmp:
        stage = Path(tmp) / stem
        stage.mkdir()
        for document in [ROOT / "README.md", *ROOT.glob("LICENSE*")]:
            if document.is_file():
                shutil.copy2(document, stage)
        if platform == "windows_amd64":
            shutil.copy2(binary, out / (stem + ".exe"))
            shutil.copy2(binary, stage / "velt-gpui.exe")
            shutil.make_archive(str(out.resolve() / stem), "zip", tmp, stem)
        else:
            if platform == "linux_amd64":
                shutil.copy2(binary, out / stem)
                shutil.copy2(binary, stage / "velt-gpui")
                shutil.copy2(ROOT / "src-tauri/icons/icon.svg", stage / "io.velt.gpui.svg")
            else:
                mac_bundle(stage, binary, version, platform, out / (stem + ".dmg"))
            with tarfile.open(out / (stem + ".tar.gz"), "w:gz") as archive:
                archive.add(stage, arcname=stem)
    check_files(out, catalog(version)["gpui"][platform])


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
                    exe = info["CFBundleExecutable"]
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
    directories = {f"release-{client}-{platform}": files
                   for client, builds in assets.items() for platform, files in builds.items()}
    if {p.name for p in args.artifacts.iterdir()} != set(directories):
        raise SystemExit("Expected a separate artifact for each client and target")
    for folder, names in directories.items():
        check_files(args.artifacts / folder, names)
    out = args.out
    out.mkdir(parents=True, exist_ok=False)
    checksums = []
    for path in sorted(args.artifacts.glob("*/*"), key=lambda p: p.name):
        if (out / path.name).exists():
            raise SystemExit(f"Duplicate filename: {path.name}")
        shutil.copy2(path, out)
        with (out / path.name).open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        checksums.append(f"{digest}  {path.name}\n")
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
    package = commands.add_parser("gpui")
    package.add_argument("--platform", choices=FORMATS, required=True)
    package.add_argument("--binary", type=Path, required=True)
    verify = commands.add_parser("assemble")
    verify.add_argument("--artifacts", type=Path, required=True)
    verify.add_argument("--repo", required=True)
    for command in (package, verify):
        command.add_argument("--version", required=True)
        command.add_argument("--out", type=Path, default=Path("release-assets"))
    args = parser.parse_args()
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", args.version):
        parser.error("version must be X.Y.Z")
    if args.command == "gpui":
        package_gpui(args)
    else:
        assemble(args)


if __name__ == "__main__":
    main()
