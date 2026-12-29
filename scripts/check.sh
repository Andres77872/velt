#!/usr/bin/env bash
# Fast verification: Rust unit/integration tests, TypeScript check, Vite build, and CSP audit.
# Usage: ./scripts/check.sh [--core-only]

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"

CORE_ONLY=false
for arg in "$@"; do
  case "$arg" in
    --core-only) CORE_ONLY=true ;;
    *) die "Unknown option: $arg (supported: --core-only)" ;;
  esac
done

require_cmd cargo
ensure_node_modules

if [[ "$CORE_ONLY" == true ]]; then
  info "Running velt-core tests..."
  cargo test --locked -p velt-core
else
  info "Running workspace Rust tests (velt-core + velt-desktop + src-tauri)..."
  cargo test --locked --workspace
fi

info "Running TypeScript typecheck..."
npm run typecheck

info "Building frontend bundle..."
npm run build

info "Checking CSP compliance (no inline style= attributes in ui/**/*.ts)..."
if grep -rnE --include='*.ts' '\bstyle[[:space:]]*=[[:space:]]*["'\'']' "$ROOT_DIR/ui"; then
  die "Inline style= attribute detected in ui/ (violates style-src 'self' CSP)."
fi

info "All checks passed."
