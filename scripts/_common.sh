#!/usr/bin/env bash
# Shared helpers for Velt build and run scripts.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

info() {
  printf '\033[1;34m[velt]\033[0m %s\n' "$*"
}

warn() {
  printf '\033[1;33m[velt]\033[0m %s\n' "$*" >&2
}

die() {
  printf '\033[1;31m[velt]\033[0m %s\n' "$*" >&2
  exit 1
}

require_cmd() {
  command -v "$1" >/dev/null 2>&1 || die "Required command '$1' not found in PATH."
}

ensure_node_modules() {
  require_cmd node
  require_cmd npm
  if [ ! -d "$ROOT_DIR/node_modules" ]; then
    info "Installing npm dependencies (npm ci)..."
    npm ci
  fi
}

check_linux_desktop_deps() {
  [ "$(uname -s)" = "Linux" ] || return 0
  require_cmd pkg-config

  local missing=()
  pkg-config --exists webkit2gtk-4.1 || missing+=("libwebkit2gtk-4.1-dev")
  pkg-config --exists gtk+-3.0 || missing+=("libgtk-3-dev")
  pkg-config --exists dbus-1 || missing+=("libdbus-1-dev")
  pkg-config --exists librsvg-2.0 || missing+=("librsvg2-dev")
  if ! pkg-config --exists ayatana-appindicator3-0.1 && ! pkg-config --exists appindicator3-0.1; then
    missing+=("libayatana-appindicator3-dev")
  fi

  if [ "${#missing[@]}" -gt 0 ]; then
    warn "Missing Linux desktop development packages: ${missing[*]}"
    warn "Install them on Ubuntu/Debian with:"
    printf '  sudo apt install %s\n' "${missing[*]}" >&2
    exit 1
  fi
}
