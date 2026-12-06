# Updates & Releases

Velt implements a **custom, zero-plugin Rust updater** (`crates/velt-core/src/update/` + `src-tauri/src/updater/`) backed by GitHub Releases (`latest.json` + SHA-256 `velt_${VERSION}_checksums.txt`). It deliberately avoids `tauri-plugin-updater` and exposes **zero** updater/process plugin capabilities to the WebView.

> [!IMPORTANT]
> Releases are currently **unsigned** (no Minisign Ed25519 signatures, no Apple Developer ID notarization, no Windows Authenticode signing). Linux AppImage and Linux Quick Install support atomic in-app `SelfUpdate` verified by HTTPS + host allowlist + SHA-256; macOS, Windows, Linux `.deb`, and portable builds use `NotifyOnly` with guided manual upgrade flows. See [Security, Secrets & Threat Model](../guides/security-and-secrets.md#5-updater-security-posture-mitigated-vs-open) and [Open Backlog & Deferred Blueprints](../roadmap/backlog-and-deferred.md#1-code-signing-minisign-and-macos-notarization-playbook) for the cryptographic signing roadmap.

---

## 1. Updater Architecture & State Machine

| Layer | Files | Responsibility |
| --- | --- | --- |
| **Headless Core** | `crates/velt-core/src/update/{mod,version,manifest,client,install}.rs` | Custom zero-dep `SemVer` (`!remote.is_prerelease() && remote > current`), 24 h cooldown (`is_check_due`), strict HTTPS + GitHub host/path URL allowlists, `16 KiB` UTF-8 notes truncation, isolated `UpdateClient` (`User-Agent: Velt/{version}`), cancellable SHA-256 streaming download, atomic AppImage & Quick Install archive swaps. |
| **Desktop Host** | `src-tauri/src/updater/{mod,detect}.rs`, `src-tauri/src/commands/updates.rs`, `src-tauri/src/tray.rs` | `InstallKind` detection, background polling (`15 s` startup delay, `6 h` wake / `24 h` persisted cooldown), single-flight `op_lock`, 8 IPC commands, `"update-state"` event emission, tray menu sync, `handle.request_restart()`. |
| **Frontend Surfaces** | `ui/shell/{updates,app_message}.ts`, `ui/settings/tabs/general.ts`, `ui/lib/markdown.ts` | Header `#settings-button.has-update` / `.has-update-warn` dot, non-blocking `#update-banner` (`role="status"`), Settings → General `#updates-section` (`<progress>`, zero inline `style=`, sanitized `<details class="release-notes">`), `showManualUpgradeMessage` modal for unsigned macOS/Windows, and `confirmRestartForUpdate` guard. |

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Checking: "Manual check or 24h auto-check"
    Checking --> UpToDate: "remote <= current"
    Checking --> Available: "remote > current (stable)"
    Checking --> Error: "Manual check failed"
    Checking --> Idle: "Background check failed (silent)"
    Available --> Downloading: "install_update (SelfUpdate only)"
    Downloading --> Available: "cancel_update_download"
    Downloading --> Error: "Network / SHA-256 mismatch"
    Downloading --> Installing: "SHA-256 verified (non-cancellable)"
    Installing --> ReadyToRestart: "Atomic swap succeeded"
    Installing --> Error: "Swap failed"
    ReadyToRestart --> [*]: "confirmRestartForUpdate -> request_restart()"
```

### Critical Implementation Invariants
- **Always read `handle.package_info().version`:** Never use `env!("CARGO_PKG_VERSION")`. CI injects the release tag version via `tauri build --config '{"version":"..."}'` without editing `Cargo.toml`.
- **Cache `current_binary()` at startup:** `UpdaterService::new()` resolves `tauri::process::current_binary(&handle.env())` before any in-place binary replacement can mark `/proc/self/exe` `(deleted)`.
- **Single-instance ordering:** `tauri-plugin-single-instance` (`2.5.5`) is registered first in `src-tauri/src/lib.rs` so `handle.request_restart()` reliably hands off to the new binary.
- **Session-loss confirmation guard (`confirmRestartForUpdate` in `ui/shell/updates.ts`):** Both the in-panel Restart CTA and tray `"Restart to update"` (`"request-update-restart"`) prompt before restarting whenever there is an active stream, active voice mode (`voice.mode !== "idle"`), unsent draft/attachments, conversation turns, or session-only API keys (profiles, search providers, Fish Audio).

---

## 2. Install-Kind Capability Matrix (`src-tauri/src/updater/detect.rs`)

| Runtime Condition | `InstallKind` | `UpdateCapability` | `capability_reason` | `manual_command` |
| --- | --- | --- | --- | --- |
| Debug build, no `VELT_UPDATE_ENDPOINT` | `Development` | `DevDisabled` | `update.reason_dev` | `None` |
| Debug build + `VELT_UPDATE_ENDPOINT` *(gated `#[cfg(debug_assertions)]`)* | macOS: `MacOsApp`, Win: `WindowsNsis`, Linux: `Development` | `NotifyOnly` | OS unsigned reason (Linux `None`) | macOS: `install.sh` |
| Linux: `$APPIMAGE` set, regular file, writable parent, `x86_64` | `LinuxAppImage` | **`SelfUpdate`** | `None` | `None` |
| Linux: `$APPIMAGE` set, read-only or non-`x86_64` | `LinuxAppImage` | `NotifyOnly` | `reason_readonly` / `reason_portable` | `None` |
| Linux: canonical exe == `~/.local/bin/velt`, regular file, writable parent, `x86_64` | `LinuxQuickInstall` | **`SelfUpdate`** | `None` | `curl -sSL .../scripts/install.sh \| bash` |
| Linux: exe under `/usr/bin` or `/usr/local/bin` | `LinuxDeb` | `NotifyOnly` | `update.reason_package` | `sudo apt install ./velt_{ver}_linux_amd64.deb` |
| Linux: other path | `LinuxPortable` | `NotifyOnly` | `update.reason_portable` | `None` |
| macOS: path starts with `/Volumes/` or contains `/AppTranslocation/` | `MacOsApp` | `NotifyOnly` | `update.reason_move_to_apps` | `curl -sSL .../scripts/install.sh \| bash` |
| macOS: other path | `MacOsApp` | `NotifyOnly` | `update.reason_unsigned_macos` | `curl -sSL .../scripts/install.sh \| bash` |
| Windows: sibling `uninstall.exe` exists | `WindowsNsis` | `NotifyOnly` | `update.reason_unsigned_windows` | `None` |
| Windows: exe == `%LOCALAPPDATA%\Programs\Velt\velt.exe` (no `uninstall.exe`) | `WindowsQuickInstall` | `NotifyOnly` | `update.reason_unsigned_windows` | `irm .../scripts/install.ps1 \| iex` |
| Windows: portable mode (`--features portable`, `--portable`, or sibling `velt.portable`) or other path | `WindowsPortable` | `NotifyOnly` | `update.reason_unsigned_windows` | `None` |

### How Self-Update vs. Manual Guidance Works

- **Manifest lookup (`client.rs`):** Fetches `https://github.com/Andres77872/velt/releases/latest/download/latest.json` (max `256 KiB`, 10 s connect / 15 s read, max 8 allowlisted redirects). If the default endpoint returns `404`, falls back to `HEAD https://github.com/Andres77872/velt/releases/latest` and parses `/releases/tag/vX.Y.Z`.
- **Linux `SelfUpdate` (`LinuxAppImage` & `LinuxQuickInstall`):**
  1. Fetches `velt_{ver}_checksums.txt` (max `64 KiB`) and extracts the expected 64-hex SHA-256 for the exact asset basename.
  2. Streams download (`<= 256 MiB`, 30 s per-chunk timeout, cancellable via `DownloadCancel`, progress throttled to ≤ 10 Hz / ≥ 2%) while hashing incrementally with `sha2::Sha256`. Rejects mismatch with `error.update_signature`.
  3. On `spawn_blocking` (non-cancellable `Installing`): rejects symlinks via `symlink_metadata()`, writes into a same-directory `NamedTempFile`, calls `sync_all()` + `chmod 0o755`, and atomically calls `persist()`. For `LinuxQuickInstall`, also validates `tar -tzf` against leading `/` or `..`, updates `$XDG_DATA_HOME/io.velt.desktop/.installed-version` (`"{version} {sha256}"`), and refreshes `.desktop`/icons.
- **macOS & Windows `NotifyOnly`:** Uses amber warning chrome (`.has-update-warn`, `data-tone="warning"`) and opens `showManualUpgradeMessage` (`ui/shell/app_message.ts`) with tailored upgrade steps (NSIS vs Windows Quick Install vs Windows Portable vs macOS + SmartScreen / Gatekeeper / `/Volumes` guidance), copyable Terminal/PowerShell command, sanitized release notes, `Skip vX`, and `Download vX` (`open_release_page`).

---

## 3. CI Release Pipeline & Artifact Contract

Defined in [`.github/workflows/release.yml`](../../../.github/workflows/release.yml) (triggers on `push` to `master` with `paths-ignore: ['docs/**']`, plus `workflow_dispatch` with optional `release_as` SemVer override).

1. **`prepare` (`ubuntu-22.04`, `contents: write`):** Runs `./scripts/check.sh --core-only`, computes the next patch tag `vX.Y.(Z+1)` (or validates `release_as > latest`), and pushes an annotated git tag.
2. **`build-linux` (`ubuntu-22.04`):** Runs `cargo test --locked -p velt`, builds `.deb` and `.AppImage` (`NO_STRIP=true`, `APPIMAGE_EXTRACT_AND_RUN=1`), and packages portable `.tar.gz` via `scripts/package-tar.sh`.
3. **`build-macos` (`macos-latest`, `arm64` + `amd64`):** Runs host tests on `arm64`, builds unsigned `.dmg` + `Velt.app`, asserts `NSMicrophoneUsageDescription` via `plutil`, and packages `.tar.gz` via `scripts/package-tar.sh`.
4. **`build-windows` (`windows-latest`, `amd64`):** Runs `cargo test --locked --workspace` and `cargo test --locked -p velt --features portable`, builds unsigned NSIS `_setup.exe` (`installMode: currentUser`, `embedBootstrapper`), packages standard `.zip` via `scripts/package-zip.ps1` (consumed by `scripts/install.ps1`), then builds and collects the standalone portable executable `_portable.exe` (`--no-bundle --features portable`).
5. **`publish` (`ubuntu-latest`, `contents: write`):**
   - Generates `velt_${VERSION}_checksums.txt` (`LC_ALL=C sha256sum velt_*`).
   - Generates `latest.json` (`{ version, tag, pub_date, notes, release_url }`) using `gh api repos/.../releases/generate-notes`.
   - **Atomic draft-then-publish:** Creates the release as `--draft`, uploads all `velt_*` files, uploads `latest.json` last, then flips `gh release edit --draft=false --latest`.

### Release Asset Naming Contract (Shared With `install.sh` & `install.ps1`)

Never rename or drop these assets without updating `crates/velt-core/src/update/manifest.rs`, `scripts/install.sh`, and `scripts/install.ps1`:

- `velt_${VER}_linux_amd64.deb`, `velt_${VER}_linux_amd64.AppImage`, `velt_${VER}_linux_amd64.tar.gz`
- `velt_${VER}_darwin_arm64.dmg`, `velt_${VER}_darwin_arm64.tar.gz`, `velt_${VER}_darwin_amd64.dmg`, `velt_${VER}_darwin_amd64.tar.gz`
- `velt_${VER}_windows_amd64_setup.exe`, `velt_${VER}_windows_amd64_portable.exe`, `velt_${VER}_windows_amd64.zip`
- `velt_${VER}_checksums.txt`, `latest.json`

---

## 4. Release Rollback Runbook

If a published release (`vX.Y.Z`) ships with a regression:

1. **Never overwrite binaries under an existing published tag** (breaks SHA-256 verification and CDN caching).
2. **Immediately halt new rollouts:** Mark the bad GitHub Release as **draft** or **prerelease** (or delete its `latest.json` asset) so `releases/latest/download/latest.json` reverts to the previous healthy release.
3. **Ship a forward hotfix (`vX.Y.(Z+1)`):** Because Velt strictly rejects downgrades (`remote > current`), users who already upgraded to the broken version recover by receiving the higher SemVer hotfix tag.
4. **Verify after recovery:** Confirm `curl -sSL https://github.com/Andres77872/velt/releases/latest/download/latest.json` returns the intended version and SHA-256 entries in `velt_${VER}_checksums.txt` match every hosted asset.

> For open updater items (Minisign signing, macOS Developer ID notarization, `ci.yml` separation, `last_checked_at` UI display, and shutting down `ManagedAudio`/Wayland portal inside `UpdaterService::restart()`), see [Open Backlog & Deferred Blueprints](../roadmap/backlog-and-deferred.md).
