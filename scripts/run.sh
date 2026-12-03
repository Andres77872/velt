#!/usr/bin/env bash
# Run the compiled Velt desktop binary (builds first if --build is passed).
# Usage:
#   ./scripts/run.sh                    # Run target/release/velt (or target/debug/velt)
#   ./scripts/run.sh --show             # Show/focus the Velt panel
#   ./scripts/run.sh --background       # Start resident in the tray
#   ./scripts/run.sh --debug            # Prefer target/debug/velt
#   ./scripts/run.sh --build            # Build release binary first, then run

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"

PREFER_DEBUG=0
BUILD_FIRST=0
APP_ARGS=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --debug)
      PREFER_DEBUG=1
      shift
      ;;
    --build)
      BUILD_FIRST=1
      shift
      ;;
    -h|--help)
      sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      APP_ARGS+=("$1")
      shift
      ;;
  esac
done

if [ "$BUILD_FIRST" -eq 1 ]; then
  if [ "$PREFER_DEBUG" -eq 1 ]; then
    "$ROOT_DIR/scripts/dev.sh"
    exit 0
  fi
  "$ROOT_DIR/scripts/build.sh" --no-bundle --skip-tests
fi

BIN=""
if [ "$PREFER_DEBUG" -eq 1 ] && [ -x "$ROOT_DIR/target/debug/velt" ]; then
  BIN="$ROOT_DIR/target/debug/velt"
elif [ -x "$ROOT_DIR/target/release/velt" ]; then
  BIN="$ROOT_DIR/target/release/velt"
elif [ -x "$ROOT_DIR/target/debug/velt" ]; then
  BIN="$ROOT_DIR/target/debug/velt"
else
  die "No compiled Velt binary found. Run './scripts/dev.sh' or './scripts/build.sh --no-bundle' first."
fi

info "Running $BIN${APP_ARGS:+ ${APP_ARGS[*]}}"
exec "$BIN" ${APP_ARGS[@]+"${APP_ARGS[@]}"}
