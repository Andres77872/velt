#!/usr/bin/env bash
# Build Velt (frontend + Rust Tauri binary) and run it in development mode.
# Usage: ./scripts/dev.sh [--no-watch] [extra tauri dev args...]

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"

require_cmd cargo
ensure_node_modules
check_linux_desktop_deps

if pgrep -x quick-ask >/dev/null 2>&1; then
  warn "An older 'quick-ask' process is still running. Quit it from the tray if you want to avoid shortcut conflicts."
fi

info "Building frontend (TypeScript + Vite)..."
npm run build

info "Building and launching Velt in dev mode..."
exec npm run tauri -- dev "$@"
