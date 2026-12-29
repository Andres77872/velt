#!/usr/bin/env bash
# Run the Linux prototype with its own Rust toolchain, workspace and lockfile.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../native"
exec cargo run --locked --release -- "$@"
