#!/usr/bin/env bash
# Test, build, and bundle a production release of Velt.
# Usage:
#   ./scripts/build.sh                         # Build Linux (.deb, .AppImage, .tar.gz) or macOS (.dmg)
#   ./scripts/build.sh --no-bundle             # Build optimized release binary only
#   ./scripts/build.sh --skip-tests            # Skip cargo test before bundling
#   ./scripts/build.sh --bundles deb           # Build specific bundle(s): deb, appimage, rpm, dmg, app, tar
#   ./scripts/build.sh --bundles deb,appimage  # Comma-separated bundle targets
#   ./scripts/build.sh --tar / --no-tar        # Force-enable or skip portable .tar.gz archive

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"

require_cmd cargo
ensure_node_modules
check_linux_desktop_deps

SKIP_TESTS=0
NO_BUNDLE=0
BUNDLES=""
BUNDLES_EXPLICIT=0
BUILD_TAR=""
EXTRA_ARGS=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --skip-tests)
      SKIP_TESTS=1
      shift
      ;;
    --no-bundle)
      NO_BUNDLE=1
      shift
      ;;
    --tar)
      BUILD_TAR=1
      shift
      ;;
    --no-tar)
      BUILD_TAR=0
      shift
      ;;
    --bundles)
      [ "$#" -ge 2 ] || die "--bundles requires a value (e.g. deb, appimage, deb,appimage,tar, dmg)."
      BUNDLES="$2"
      BUNDLES_EXPLICIT=1
      shift 2
      ;;
    -h|--help)
      sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      EXTRA_ARGS+=("$1")
      shift
      ;;
  esac
done

if [ "$SKIP_TESTS" -eq 0 ]; then
  info "Running velt-core tests..."
  cargo test --locked -p velt-core
fi

info "Running TypeScript typecheck..."
npm run typecheck

if [ "$NO_BUNDLE" -eq 1 ]; then
  info "Building optimized Velt binary (no installer bundle)..."
  npm run tauri -- build --no-bundle ${EXTRA_ARGS[@]+"${EXTRA_ARGS[@]}"}
  info "Binary ready: $ROOT_DIR/target/release/velt"
  if [ "$BUILD_TAR" = "1" ]; then
    TAR_PATH="$("$ROOT_DIR/scripts/package-tar.sh")"
    info "Archive: $TAR_PATH"
  fi
  exit 0
fi

HOST_OS="$(uname -s)"
if [ "$BUNDLES_EXPLICIT" -eq 0 ]; then
  case "$HOST_OS" in
    Linux)
      BUNDLES="deb,appimage"
      BUILD_TAR="${BUILD_TAR:-1}"
      ;;
    Darwin)
      BUNDLES="dmg"
      BUILD_TAR="${BUILD_TAR:-0}"
      ;;
    *)
      BUNDLES="all"
      BUILD_TAR="${BUILD_TAR:-0}"
      ;;
  esac
else
  BUILD_TAR="${BUILD_TAR:-0}"
fi

# Separate pseudo-target 'tar' from native Tauri bundle targets.
TAURI_BUNDLES=()
IFS=',' read -r -a RAW_BUNDLES <<< "$BUNDLES"
for b in "${RAW_BUNDLES[@]}"; do
  case "$b" in
    tar|tar.gz)
      BUILD_TAR=1
      ;;
    "")
      ;;
    *)
      TAURI_BUNDLES+=("$b")
      ;;
  esac
done

if [ "${#TAURI_BUNDLES[@]}" -eq 0 ]; then
  info "Building optimized Velt binary for archive packaging..."
  npm run tauri -- build --no-bundle ${EXTRA_ARGS[@]+"${EXTRA_ARGS[@]}"}
else
  TAURI_BUNDLES_CSV="$(IFS=,; echo "${TAURI_BUNDLES[*]}")"
  info "Building Velt release package (bundles: $TAURI_BUNDLES_CSV)..."
  if [ "$HOST_OS" = "Linux" ] && [[ ",$TAURI_BUNDLES_CSV," == *",appimage,"* || "$TAURI_BUNDLES_CSV" = "all" ]]; then
    # Cargo [profile.release] already strips the binary; NO_STRIP avoids
    # linuxdeploy's bundled strip choking on newer ELF RELR sections.
    # APPIMAGE_EXTRACT_AND_RUN allows linuxdeploy/appimagetool to run without FUSE.
    APPIMAGE_EXTRACT_AND_RUN="${APPIMAGE_EXTRACT_AND_RUN:-1}" \
      NO_STRIP="${NO_STRIP:-true}" \
      npm run tauri -- build --bundles "$TAURI_BUNDLES_CSV" ${EXTRA_ARGS[@]+"${EXTRA_ARGS[@]}"}
  else
    npm run tauri -- build --bundles "$TAURI_BUNDLES_CSV" ${EXTRA_ARGS[@]+"${EXTRA_ARGS[@]}"}
  fi
fi

TAR_PATH=""
if [ "$BUILD_TAR" = "1" ]; then
  info "Packaging portable .tar.gz archive..."
  TAR_PATH="$("$ROOT_DIR/scripts/package-tar.sh")"
fi

latest_match() {
  local dir="$1"
  local pattern="$2"
  [ -d "$dir" ] || return 0
  find "$dir" -maxdepth 1 -type f -name "$pattern" -printf '%T@ %p\n' 2>/dev/null \
    | sort -nr \
    | head -n 1 \
    | cut -d' ' -f2-
}

info "Release build complete."
if [ "$HOST_OS" = "Linux" ]; then
  if [ "${#TAURI_BUNDLES[@]}" -gt 0 ]; then
    TAURI_BUNDLES_CSV="$(IFS=,; echo "${TAURI_BUNDLES[*]}")"
    if [[ ",$TAURI_BUNDLES_CSV," == *",deb,"* || "$TAURI_BUNDLES_CSV" = "all" ]]; then
      DEB_PATH="$(latest_match "$ROOT_DIR/target/release/bundle/deb" 'Velt_*.deb')"
      if [ -n "$DEB_PATH" ]; then
        info "Debian package: $DEB_PATH"
        info "Install with:   sudo apt install \"$DEB_PATH\""
      fi
    fi
    if [[ ",$TAURI_BUNDLES_CSV," == *",appimage,"* || "$TAURI_BUNDLES_CSV" = "all" ]]; then
      APPIMAGE_PATH="$(latest_match "$ROOT_DIR/target/release/bundle/appimage" 'Velt_*.AppImage')"
      if [ -n "$APPIMAGE_PATH" ]; then
        info "AppImage:       $APPIMAGE_PATH"
        info "Run with:       chmod +x \"$APPIMAGE_PATH\" && \"$APPIMAGE_PATH\""
      fi
    fi
    if [[ ",$TAURI_BUNDLES_CSV," == *",rpm,"* || "$TAURI_BUNDLES_CSV" = "all" ]]; then
      RPM_PATH="$(latest_match "$ROOT_DIR/target/release/bundle/rpm" 'Velt-*.rpm')"
      if [ -n "$RPM_PATH" ]; then
        info "RPM package:    $RPM_PATH"
      fi
    fi
  fi
  if [ -n "$TAR_PATH" ]; then
    info "Tar archive:    $TAR_PATH"
  fi
elif [ "$HOST_OS" = "Darwin" ]; then
  DMG_PATH="$(find "$ROOT_DIR/target/release/bundle/dmg" -maxdepth 1 -type f -name 'Velt_*.dmg' 2>/dev/null | head -n 1 || true)"
  if [ -n "$DMG_PATH" ]; then
    info "Disk image:     $DMG_PATH"
  fi
  if [ -n "$TAR_PATH" ]; then
    info "Tar archive:    $TAR_PATH"
  fi
fi
