"""Check the graph Cargo actually builds, including platform-specific build dependencies."""
import argparse
import subprocess

TARGETS = (
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
)


def verify(target):
    cmd = ["cargo", "tree", "--locked", "--target", target, "-p", "velt", "--all-features",
           "--edges", "normal,build", "--prefix", "none", "--format", "{p}"]
    packages = {row.split()[0] for row in subprocess.check_output(cmd, text=True).splitlines() if row}
    forbidden = sorted(name for name in packages if name == "tauri"
                       or name.startswith(("tauri-", "wry", "webkit2gtk", "webview2-com")))
    if forbidden:
        raise SystemExit(f"{target}: unexpected web runtime dependencies: {forbidden}")
    missing = {"velt", "velt-core", "velt-desktop", "gpui", "gpui-kit"} - packages
    if missing:
        raise SystemExit(f"{target}: missing native packages: {sorted(missing)}")
    print(f"{target}: GPUI + GPUI Kit, {len(packages)} package names")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=TARGETS)
    selected = parser.parse_args().target
    for triple in ([selected] if selected else TARGETS):
        verify(triple)
