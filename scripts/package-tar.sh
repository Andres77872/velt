#!/usr/bin/env bash
# Package a portable .tar.gz release archive for Linux or macOS.
# Usage:
#   ./scripts/package-tar.sh [--version 1.0.0] [--arch amd64] [--out-dir target/release/bundle/tar]
#   ./scripts/package-tar.sh --os linux --binary target/release/velt
#   ./scripts/package-tar.sh --os darwin --app target/release/bundle/macos/Velt.app

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"

OS=""
ARCH=""
VERSION=""
BINARY=""
APP_BUNDLE=""
OUT_DIR="$ROOT_DIR/target/release/bundle/tar"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --os)
      [ "$#" -ge 2 ] || die "--os requires a value (linux or darwin)."
      OS="$2"
      shift 2
      ;;
    --arch)
      [ "$#" -ge 2 ] || die "--arch requires a value (e.g. amd64, arm64)."
      ARCH="$2"
      shift 2
      ;;
    --version)
      [ "$#" -ge 2 ] || die "--version requires a value (e.g. 1.0.0)."
      VERSION="${2#v}"
      shift 2
      ;;
    --binary)
      [ "$#" -ge 2 ] || die "--binary requires a path."
      BINARY="$2"
      shift 2
      ;;
    --app)
      [ "$#" -ge 2 ] || die "--app requires a path to Velt.app."
      APP_BUNDLE="$2"
      shift 2
      ;;
    --out-dir)
      [ "$#" -ge 2 ] || die "--out-dir requires a directory path."
      OUT_DIR="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '2,6p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      die "Unknown argument: $1"
      ;;
  esac
done

if [ -z "$OS" ]; then
  case "$(uname -s)" in
    Linux)  OS="linux" ;;
    Darwin) OS="darwin" ;;
    *)      die "Unsupported OS: $(uname -s)" ;;
  esac
fi

if [ -z "$ARCH" ]; then
  case "$(uname -m)" in
    x86_64|amd64)   ARCH="amd64" ;;
    aarch64|arm64)  ARCH="arm64" ;;
    *)              ARCH="$(uname -m)" ;;
  esac
fi

if [ -z "$VERSION" ]; then
  VERSION="$(node -p 'require("./src-tauri/tauri.conf.json").version')"
fi

STAGE_NAME="velt_${VERSION}_${OS}_${ARCH}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

STAGE_DIR="$TMP_DIR/$STAGE_NAME"
mkdir -p "$STAGE_DIR" "$OUT_DIR"

if [ "$OS" = "linux" ]; then
  BINARY="${BINARY:-$ROOT_DIR/target/release/velt}"
  [ -x "$BINARY" ] || die "Linux release binary not found or not executable: $BINARY"

  cp -p "$BINARY" "$STAGE_DIR/velt"
  chmod 0755 "$STAGE_DIR/velt"
  cp "$ROOT_DIR/src-tauri/linux/io.velt.desktop.desktop" "$STAGE_DIR/io.velt.desktop.desktop"
  cp "$ROOT_DIR/src-tauri/icons/icon.svg" "$STAGE_DIR/velt.svg"
  cp "$ROOT_DIR/src-tauri/icons/icon.png" "$STAGE_DIR/velt.png"
elif [ "$OS" = "darwin" ]; then
  APP_BUNDLE="${APP_BUNDLE:-$ROOT_DIR/target/release/bundle/macos/Velt.app}"
  [ -d "$APP_BUNDLE" ] || die "macOS app bundle not found: $APP_BUNDLE"

  cp -Rp "$APP_BUNDLE" "$STAGE_DIR/Velt.app"
else
  die "Unsupported --os value: $OS (expected linux or darwin)."
fi

if [ -f "$ROOT_DIR/README.md" ]; then
  cp "$ROOT_DIR/README.md" "$STAGE_DIR/README.md"
fi
for license in "$ROOT_DIR"/LICENSE*; do
  if [ -f "$license" ]; then
    cp "$license" "$STAGE_DIR/"
  fi
done

ARCHIVE_PATH="$OUT_DIR/${STAGE_NAME}.tar.gz"
tar -C "$TMP_DIR" -czf "$ARCHIVE_PATH" "$STAGE_NAME"
printf '%s\n' "$ARCHIVE_PATH"
