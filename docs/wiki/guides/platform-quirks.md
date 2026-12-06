# Platform Quirks & OS Engineering Notes

Hard-won OS-specific constraints discovered and encoded in Velt across **Linux**, **macOS**, and **Windows**. Read this page before modifying desktop integration, clipboard, audio I/O, vaults, or packaging.

---

## 1. Linux (Wayland, X11, PipeWire, Packaging)

### Global Shortcuts & Wayland Focus (`src-tauri/src/desktop/portal.rs`)
- `tauri-plugin-global-shortcut` wraps `global-hotkey`, which is **X11-only** on Linux.
- On Wayland, Velt registers via `ashpd` XDG `GlobalShortcuts` (`register_host_app("io.velt.desktop")`, action `"velt-open"`, preferred trigger `CTRL+SHIFT+space`), applies any compositor-supplied `activation_token` via `gtk_window.set_startup_id(token)`, and runs an auto-reconnect loop.
- **No reliable key-release on Wayland (`ISS-09`):** Because XDG `GlobalShortcuts` does not guarantee key-release events across compositors, Push-to-Talk (`Space` hold) is strictly **in-panel** via DOM `keydown`/`keyup` + `window.blur`.
- **Fallback binding:** On compositors that require manual system shortcut bindings, Settings → General surfaces instructions to bind `velt --show` (which hands off via `tauri-plugin-single-instance`).

### Secret Service & Tokio Panic (`src-tauri/src/vault.rs`)
- `secret_service::blocking` internally calls `zbus::utils::block_on`, which **panics if invoked on any Tokio thread** — including `tokio::task::spawn_blocking`!
- **Rule:** All Linux Secret Service operations must run on a dedicated raw OS thread (`std::thread::spawn` via `run_vault_op`).

### GTK Clipboard & WebKitGTK Paste Gaps (`src-tauri/src/desktop/clipboard.rs`, `ui/features/shortcuts.ts`)
- Reading clipboard image data synchronously on the GTK main thread can deadlock when the clipboard owner is the same process or a slow Wayland client; image reads run via async GTK clipboard callbacks.
- `clipboard_probe` inspects `TARGETS` and `owner-change` metadata without pulling image payloads so focus events remain zero-cost.
- **WebKitGTK image-paste gap:** WebKitGTK frequently omits DOM `paste` events when the clipboard holds only an image. `ui/features/shortcuts.ts` starts a `70 ms` timer on `Ctrl+V` and falls back to `ipc.clipboardImage()` if no DOM paste fires.

### Runtime `libloading` Audio (`src-tauri/src/audio_io/linux.rs`)
- Instead of linking `cpal` / ALSA / PulseAudio at compile time, Linux dynamically opens `libpulse-simple.so.0` (streams) and `libpulse.so.0` (device enumeration, filtering `.monitor` loopback sources) via `libloading`.
- **Why this matters:** Zero `libasound2-dev` / `libpulse-dev` build prerequisites, native PipeWire (`pipewire-pulse`) compatibility, zero ALSA stderr noise, and AppImages never bundle `libasound.so.2` (which breaks host audio routing).
- **Current limitation:** `pa_simple` write bursts require a larger AEC3 render-tap backlog (`120 ms` max / `40 ms` target vs `40 ms` / `10 ms` on macOS & Windows) and `pa_simple_drain()` adds 50–150 ms turn-end tail (tracked in Phase 4 of [Voice Call Optimization](../roadmap/voice-call-optimization.md)).

### AppImage & Binary Packaging (`.github/workflows/release.yml`, `src-tauri/tauri.conf.json`)
- Build Linux releases on **`ubuntu-22.04`** (oldest supported glibc + WebKitGTK 4.1 floor).
- Set `NO_STRIP=true` (prevents `linuxdeploy`'s older `strip` from failing on modern ELF `RELR` relocation sections) and `APPIMAGE_EXTRACT_AND_RUN=1` (builds cleanly without FUSE in CI).
- Keep `bundleMediaFramework: false` in `tauri.conf.json` (keeps AppImage small; Velt never uses WebKitGTK media/GStreamer).
- **Future trap if adopting `tauri::utils::platform::bundle_type()`:** `Cargo.toml` sets `strip = true`, which strips Tauri's `__TAURI_BUNDLE_TYPE` marker on Linux. Any future code depending on `bundle_type()` must change `strip = true` → `strip = "debuginfo"`.

---

## 2. macOS (13+, Apple Silicon & Intel)

### Keyboard & VoiceOver Conflict (`DEFAULT_SHORTCUT`)
- `Control+Option+Space` is macOS VoiceOver's default activation chord. Velt migrated its default global shortcut from `Ctrl+Alt+Space` to **`Ctrl+Shift+Space`** (`SHORTCUT_REVISION = 1`) to avoid clashing with VoiceOver.

### `NSPasteboard` Zero-Prompt Probing (`src-tauri/src/desktop/pasteboard.rs`)
- `objc2-app-kit` is included **solely** for `NSPasteboard`.
- `clipboard_probe` inspects only `types()` and `changeCount()` — never reading pasteboard contents on focus — so macOS does not surface unexpected clipboard-access consent prompts.

### CoreAudio, Microphone TCC & Unsigned Apps (`src-tauri/Info.plist`, `Entitlements.plist`, `audio_io/macos.rs`)
- **Mandatory `Info.plist` key (`ISS-10`):** Missing `NSMicrophoneUsageDescription` causes an immediate `SIGABRT` in bundled `Velt.app` on macOS 13+. CI verifies this key with `plutil -extract NSMicrophoneUsageDescription` on every macOS build.
- **Dev Terminal permission inheritance (`ISS-11`):** Running `./scripts/dev.sh` inherits your Terminal app's microphone TCC grant, masking broken bundle permissions until you test a packaged `.dmg` / `Velt.app` after `tccutil reset Microphone io.velt.desktop`.
- **Gatekeeper, `/Volumes/`, & Keychain ACLs:** Because releases are currently unsigned, macOS stays `NotifyOnly`. `detect.rs` detects `/Volumes/` and `/AppTranslocation/` launches to prompt users to drag `Velt.app` to `/Applications` first. Once Developer ID signing is added, keeping `CFBundleIdentifier` (`io.velt.desktop`) and Team ID constant is essential to avoid resetting macOS Keychain ACLs across updates.
- **Tauri `macOSPrivateApi`:** No-op in Tauri `>= 2.12.1`; Velt uses a standard frameless Tauri window (`NSPanel` remains an optional future escalation if Spaces/fullscreen focus regressions occur).

---

## 3. Windows (10/11, `amd64`)

### WASAPI & File Dialog COM Apartment Isolation (`src-tauri/src/audio_io/windows.rs`, `src-tauri/src/state.rs`)
- Windows `rfd` native file dialogs initialize `COINIT_APARTMENTTHREADED` (STA), while WASAPI (`cpal`) requires compatible COM initialization. Mixing them on Tokio's shared `spawn_blocking` worker pool causes `RPC_E_CHANGED_MODE` failures.
- **Rule:** Both `rfd` dialogs (`state.rs::dialog_worker`) and WASAPI enumeration/stream open (`windows.rs::run_com_op` on `"velt-win-audio"`) run on dedicated isolated OS threads.
- **Mic permission error:** `windows.rs` maps `0x80070005` (`E_ACCESSDENIED`, including localized Windows messages) to `error.mic_permission`.
- **Event-driven wakeups:** `windows.rs` already uses `WakeSignal` (`Mutex<u64>` + `Condvar`, max 20 ms wait) driven directly from `cpal` callbacks (avoiding macOS's 4 ms sleep polling).

### Credential Manager 2560-Byte Limit (`src-tauri/src/vault.rs`)
- Windows `CredWriteW` enforces a `CRED_MAX_CREDENTIAL_BLOB_SIZE` (~2560 bytes) cap per entry.
- `vault.rs::win_chunks` automatically splits larger secrets across up to 8 indexed entries and zeroes raw credential pointers before `CredFree`.

### Atomic File Writes & Defender/Indexer Locks (`crates/velt-core/src/util.rs`)
- Windows Defender and Search Indexer transiently lock newly created files, causing `NamedTempFile::persist()` to fail with `ERROR_ACCESS_DENIED` / sharing violations.
- `util.rs` wraps `persist()` in a short retry loop on Windows so saving `settings.json` or skills remains atomic and reliable.

### Shell, Clipboard, Console & Packaging Quirks
- **Clipboard (`src-tauri/src/desktop/win_clipboard.rs`):** Supports PNG format, `CF_DIB`, and `CF_HDROP` (`DragQueryFileW`) in addition to `arboard`.
- **Window focus:** Revealing the panel calls Win32 `SetForegroundWindow` to bring Velt cleanly to the front.
- **`--version` on GUI subsystem (`src-tauri/src/main.rs`):** Windows GUI-subsystem executables detach stdout/stderr; `main.rs` calls `AttachConsole` when handling `--version` so `velt --version` prints in PowerShell/CMD.
- **Reserved device filenames (`crates/velt-core/src/skills.rs`):** Skill and reference names explicitly reject Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`9`, `LPT1`–`9`).
- **NSIS & SmartScreen:** `tauri.conf.json` configures `nsis` with `installMode: "currentUser"` (no admin UAC prompt) and `webviewInstallMode: embedBootstrapper` (silent WebView2 install). Unsigned binaries trigger Defender SmartScreen ("More info → Run anyway"), documented in `README.md` and the in-app manual upgrade modal.
- **Portable executable (`--features portable`, `src-tauri/src/portable.rs`):** Built on Windows MSVC (which statically links both `vcruntime` via Tauri's default `staticVCRuntime = true` and `WebView2LoaderStatic.lib` — unlike `windows-gnu`/MinGW which requires a companion `WebView2Loader.dll`). Applies Tauri 2.12's `appDirectoriesOverride = "velt-data"` before app init so `settings.json`, `skills\`, and WebView2's `EBWebView\` live next to the `.exe` (with symlink + writability checks and a Win32 `MessageBoxW` fallback for startup errors on detached GUI-subsystem launches). API keys continue to use Windows Credential Manager or session-only RAM. Always package the standard `.zip` before building `--features portable` since both write to `target/release/velt.exe`.

---

## 4. Cross-Platform Audio Hardware Rules

- **Bluetooth HFP open ordering (`ISS-13`):** Always open `CaptureStream` *before* `PlaybackStream` in duplex Voice Call mode. Opening the mic triggers Bluetooth headsets to switch from A2DP (48 kHz output-only) to HFP (16 kHz duplex); opening playback afterward ensures sample-rate negotiation sees the post-switch profile.
- **No panics on audio threads:** `Cargo.toml` sets `panic = "abort"`. Every audio callback, DSP frame loop, and stream teardown must be panic-free (zero `.unwrap()`).
