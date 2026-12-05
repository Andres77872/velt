#!/usr/bin/env bash
# Fast verification: Rust core unit/integration tests, TypeScript check, Vite build, and CSP audit.
# Usage: ./scripts/check.sh

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"

require_cmd cargo
ensure_node_modules

info "Running velt-core tests..."
cargo test --locked -p velt-core

info "Running TypeScript typecheck..."
npm run typecheck

info "Building frontend bundle..."
npm run build

info "Checking CSP compliance (no inline style= attributes in ui/**/*.ts)..."
if grep -rnE --include='*.ts' '\bstyle[[:space:]]*=[[:space:]]*["'\'']' "$ROOT_DIR/ui"; then
  die "Inline style= attribute detected in ui/ (violates style-src 'self' CSP)."
fi

info "All checks passed."
