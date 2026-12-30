#!/usr/bin/env bash
# Check the workspace or just the core library.
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"
require_cmd cargo
case "${1:-}" in
  --core-only) cargo test --locked -p velt-core ;;
  "") cargo test --locked --workspace; cargo test --locked -p velt --features portable ;;
  *) die "Usage: ./scripts/check.sh [--core-only]" ;;
esac
