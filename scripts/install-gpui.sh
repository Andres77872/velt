#!/usr/bin/env bash
# Install the native client and its launcher alongside Velt, for this user only.
set -euo pipefail

if [[ "$(uname -s)" != Linux ]]; then
    echo "Velt GPUI is available on Linux." >&2
    exit 1
fi
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
app=io.velt.gpui
bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
case "${1:-}" in
    "") (cd "$root/native" && cargo build --locked --release) ;;
    --skip-build) ;;
    *) echo "Usage: ./scripts/install-gpui.sh [--skip-build]" >&2; exit 2 ;;
esac
source_bin="$root/native/target/release/velt-gpui"
[[ -x "$source_bin" && "$("$source_bin" --version)" == "velt-gpui "* ]] || {
    echo "Compile the GPUI client before installing." >&2
    exit 1
}
mkdir -p "$bin" "$data/applications" "$data/icons/hicolor/scalable/apps"
# Rename on the same filesystem so even a running instance keeps its original image.
staged="$(mktemp "$bin/.velt-gpui.XXXXXXXX")"
trap 'rm -f -- "$staged"' EXIT
install -m 755 "$source_bin" "$staged"
mv -fT "$staged" "$bin/velt-gpui"
install -m 644 "$root/src-tauri/icons/icon.svg" "$data/icons/hicolor/scalable/apps/$app.svg"
# Escape the absolute filename as a desktop Exec argument.
python3 - "$bin/velt-gpui" "$data/applications/$app.desktop" <<'PY'
from pathlib import Path
import sys
import tempfile

binary, desktop = map(Path, sys.argv[1:])
arg = str(binary).replace("%", "%%")
for ch in ('\\', '"', '$', chr(96)):
    arg = arg.replace(ch, '\\' + ch)
arg = arg.replace('\\', '\\\\')
with tempfile.NamedTemporaryFile(mode="w", dir=desktop.parent, delete=False) as staging:
    staging.write(f"""[Desktop Entry]
Type=Application
Name=Velt (GPUI)
Comment=Open the native Velt assistant
Comment[es]=Abrir el asistente nativo de Velt
Exec="{arg}"
Icon=io.velt.gpui
StartupWMClass=io.velt.gpui
Categories=Utility;
Terminal=false
Actions=Quick;Settings;

[Desktop Action Quick]
Name=Quick entry
Name[es]=Entrada rápida
Exec="{arg}" --show

[Desktop Action Settings]
Name=Settings
Name[es]=Configuración
Exec="{arg}" --settings
""")
tmp = Path(staging.name)
tmp.chmod(0o644)
tmp.replace(desktop)
PY
printf 'Installed %s\n' "$bin/velt-gpui"
