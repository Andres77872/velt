#!/usr/bin/env bash
# Open the existing io.velt.gpui profile with the same native build as velt.
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"
cargo build --release --locked -p velt
dir="$ROOT_DIR/target/release"
stage="$(mktemp "$dir/.velt-gpui.XXXXXXXX")"
trap 'rm -f "$stage"' EXIT
install -m 755 "$dir/velt" "$stage"
mv -f "$stage" "$dir/velt-gpui"
exec "$dir/velt-gpui" "$@"
