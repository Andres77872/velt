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

workspace_version() {
  if [ -n "${VELT_VERSION:-}" ]; then
    printf '%s\n' "$VELT_VERSION"
    return
  fi
  require_cmd python3
  python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml","rb"))["workspace"]["package"]["version"])'
}
