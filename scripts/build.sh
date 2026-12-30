#!/usr/bin/env bash
# Build the native Velt executable and installer packages.
# Usage: ./scripts/build.sh [--skip-tests] [--no-bundle] [--tar | --no-tar]
#        [--bundles deb,appimage,rpm,tar | dmg,app,tar] [cargo build options]
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/_common.sh"
require_cmd cargo
skip=0
bundle=1
bundles=""
archive=""
extra=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --skip-tests) skip=1 ;;
    --no-bundle) bundle=0 ;;
    --tar) archive=1 ;;
    --no-tar) archive=0 ;;
    --bundles) [ "$#" -ge 2 ] || die "--bundles requires a value"; bundles="$2"; shift ;;
    -h|--help) sed -n '2,4p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) extra+=("$1") ;;
  esac
  shift
done
if [ "$skip" -eq 0 ]; then
  cargo test --locked --workspace
fi
cargo build --locked --release -p velt ${extra[@]+"${extra[@]}"}
if [ "$bundle" -eq 0 ] && [ "$archive" != 1 ]; then
  info "Velt ready in target/release/velt"
  exit 0
fi
case "$(uname -s)/$(uname -m)" in
  Linux/x86_64) platform=linux_amd64; defaults=deb,appimage,tar ;;
  Darwin/arm64) platform=darwin_arm64; defaults=dmg ;;
  Darwin/x86_64) platform=darwin_amd64; defaults=dmg ;;
  *) die "Unsupported packaging target. Use --no-bundle for a local build." ;;
esac
if [ "$bundle" -eq 0 ]; then
  bundles=tar
elif [ -z "$bundles" ] || [ "$bundles" = all ]; then
  bundles="$defaults"
fi
bundles="${bundles//tar.gz/tar}"
if [ "$archive" = 1 ]; then
  bundles="$bundles,tar"
elif [ "$archive" = 0 ]; then
  bundles=",$bundles,"
  bundles="${bundles//,tar,/,}"
  bundles="${bundles#,}"
  bundles="${bundles%,}"
fi
if [ -n "$bundles" ]; then
  require_cmd python3
  python3 -B scripts/release-assets.py package --local --platform "$platform" \
    --binary target/release/velt --version "$(workspace_version)" \
    --bundles "$bundles" --out target/release/bundle
  info "Bundles ready in target/release/bundle"
fi
