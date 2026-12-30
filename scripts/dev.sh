#!/usr/bin/env bash
# Build and run the desktop client in debug mode.
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"
require_cmd cargo
if [ "${1:-}" = --no-watch ]; then shift; fi
if [ "${1:-}" = -- ]; then shift; fi
exec cargo run --locked -p velt -- "$@"
