# Security, Secrets & Threat Model

Velt's core security invariant is a strict trust boundary: **the WebView is untrusted**, and **Rust owns every credential, network client, filesystem path, audio device, and update operation**.

---

## 1. Credential Storage & Route Binding

Implemented in [`crates/velt-core/src/config/credentials.rs`](../../../crates/velt-core/src/config/credentials.rs), [`profile.rs`](../../../crates/velt-core/src/config/profile.rs), and [`src-tauri/src/vault.rs`](../../../src-tauri/src/vault.rs).

### OS Native Vault (`SERVICE = "io.velt.desktop"`)

| OS | Backend | Implementation Guardrails |
| --- | --- | --- |
| **Linux** | `secret-service` (`rt-tokio-crypto-rust`) | Diffie-Hellman encrypted D-Bus transport; isolated on a raw OS thread (`run_vault_op`) because `secret_service::blocking` calls `zbus::utils::block_on` and panics on Tokio threads. |
| **macOS** | `security-framework` generic password | Uses bundle service `"io.velt.desktop"`. Note: unsigned binary replacements can trigger Keychain ACL prompts until Developer ID signing is enabled. |
| **Windows** | Win32 `CredWriteW` / `CredReadW` | `CRED_PERSIST_LOCAL_MACHINE`, auto-chunked at `2560 B` (up to 8 chunks) to work around Windows Credential Manager's 2560-byte blob limit, zeroing raw credential buffers before `CredFree`. |

### Secret-Handling Invariants

1. **Zero secrets in `settings.json` or WebView IPC:** `settings.json` stores only opaque vault references; `SettingsView` returns only key-state enums (`"saved" | "session" | "missing"`).
2. **Session-only keys (`session_keys`):** Users can opt to hold any inference, search, or Fish Audio key in RAM only (`Zeroizing<String>`). Session keys vanish on quit and trigger confirmation prompts before update restarts.
3. **Route-bound credential references:** Inference profile vault references are formatted as `<uuid>_<sha256(id, base_url, provider, auth, key_header, workspace_id)>`. Editing a profile's host, auth scheme, header name, or workspace ID invalidates the prior binding and prevents stored keys from being replayed to a different host. Both `list_models` and `test_connection_draft` enforce `profile.id == draft.id && profile.binding() == draft.binding()` before reusing a stored key and remain strictly read-only.
4. **Strict slot isolation:** Separate credential namespaces for each inference profile, each search provider (`brave`, `serper`, `exa`, `tavily`), and Fish Audio (`"fish-audio"`). Inference keys are never sent to search endpoints, Fish Audio, or GitHub update checks.
5. **Transport hygiene:** All inference, search, and Fish HTTP clients enforce `reqwest::redirect::Policy::none()` (preventing redirect-based `Authorization` header leakage), mark auth headers `HeaderValue::set_sensitive(true)`, require HTTPS for authenticated remote endpoints (allowing plain HTTP only for loopback or `Auth::None`), and block reserved HTTP headers/prefixes on custom header auth.

---

## 2. WebView, CSP & Sanitization Boundary

- **Tauri Capabilities (`src-tauri/capabilities/main.json`):** Grants only minimal window/event/webview zoom/theming permissions. **Zero** `updater:*`, `process:*`, `fs:*`, or `http:*` plugin capabilities are exposed to JS.
- **Content Security Policy (`src-tauri/tauri.conf.json`):**
  ```text
  default-src 'self'; connect-src ipc: http://ipc.localhost; img-src 'self' data: blob:; style-src 'self'; object-src 'none'; base-uri 'none'; frame-src 'none'
  ```
  - Static check in `scripts/check.{sh,ps1}` fails CI if any inline `style="..."` HTML attribute appears in `ui/**/*.ts`.
  - Lightbox `blob:` URLs are revoked unconditionally on modal `close`.
- **Markdown & Release Notes Sanitization (`ui/lib/markdown.ts`):**
  - All LLM answers and GitHub release notes pass through `DOMPurify.sanitize(..., { ALLOWED_TAGS: ALLOWED_MD_TAGS, ALLOWED_ATTR: [] })` (zero HTML attributes, zero `<a>` tags). List numbers and table alignment are set afterwards through the DOM from the parsed Markdown, as a number and as one of two fixed classes.
  - Non-citation Markdown links are reduced to plain text for `http(s)` URLs and dropped for all other schemes (`javascript:`, `data:`, `file:`).
  - External URL opening goes exclusively through Rust-validated `open_citation` (`http(s)` scheme check) and `open_release_page` (strict GitHub `https://github.com/Andres77872/velt/releases/...` prefix check).

---

## 3. Untrusted Inputs: Attachments, Search, Tools & Skills

- **Prompt-injection containment:** Attachments, web search excerpts, and imported `SKILL.md` files are treated as untrusted data. Tool execution is gated by Rust intersecting profile permissions × model capabilities × credentials × resource presence. Tool arguments cannot specify target hosts, custom headers, credentials, or arbitrary file paths.
- **Long texts in Anthropic's prompt cache:** On Anthropic connections, messages with 16 KiB of text or more are marked for its [prompt cache](https://platform.claude.com/docs/en/build-with-claude/prompt-caching). Anthropic holds a representation of them in memory, not at rest, for at least five minutes after the last request that used them, and doesn't share it between organizations. Velt marks nothing for the other providers.
- **Filesystem & symlink safety:** `read_bounded` (`util.rs`), `Skills::read/save/delete/remove_reference` (`skills.rs`), and updater swaps (`update/install.rs`) verify every path via `symlink_metadata()` to block symlink traversal and enforce strict byte/dimension caps (`16 MiB` import, `6 MiB` turn, `24 KiB` skill, `12 KiB` reference, `1 MiB` search response).
- **YAML DoS defense (`skills.rs`):** Frontmatter parsing uses `serde-saphyr` with `max_aliases: 0`, `max_anchors: 0`, `max_depth: 8`, `max_nodes: 128`, and an `8192 B` frontmatter cap (blocks billion-laughs / anchor bombs).
- **Atomic file writes (`util.rs`):** `settings.json`, skills, and Linux binary swaps write to same-directory `NamedTempFile`s and atomically `persist()` (with retry on transient Windows Defender/Indexer locks).

---

## 4. Voice Privacy & Cost Controls

- **Hard-pinned Fish Audio hosts:** `api.fish.audio` (REST & WSS) is hardcoded in `crates/velt-core/src/audio/fish/mod.rs` with `redirect::Policy::none()`.
- **Ephemeral RAM-only audio:** Zero recordings, WAV files, or TTS audio buffers are ever written to disk. Buffers are dropped immediately on stop, cancel, or teardown.
- **No-hot-mic invariant (`ISS-16`):**
  - Pressing `Escape` cancels dictation / stops Read-Aloud / interrupts or ends Voice Call *before* hiding the panel.
  - `hide_panel`, window `CloseRequested`, `new_chat`, `quit`, and tray `"Stop microphone"` all invoke `AudioService` teardown immediately (`stop_mic_on_hide` defaults to `true`).
  - Startup commits `ConnectingCall → ActiveCall` atomically; cancelling mid-connect drops `CaptureStream` synchronously.
  - OS tray icon updates tooltip (`"Velt · Listening"`) and exposes `"Stop microphone"` whenever `AudioService::is_mic_active()` is true.
- **Runaway-stream caps (`ISS-17`):** Dictation capped at 5 minutes (`4,800,000` samples); Voice Call enforces a 3-minute idle auto-stop (`VOICE_IDLE_TIMEOUT = 180 s`) and 30-minute hard cap (`VOICE_MAX_SESSION = 1800 s`).

---

## 5. Updater Security Posture (Mitigated vs. Open)

| Threat | Current Status | Details |
| --- | :---: | --- |
| **WebView XSS → Updater IPC Hijack** | **Mitigated** | Zero `updater:*` / `process:*` capabilities; all endpoints, SemVer checks, downloads, and restarts are Rust-owned. |
| **Release Notes XSS & Phishing URLs** | **Mitigated** | `16 KiB` UTF-8 char-boundary cap + `DOMPurify` (`ALLOWED_ATTR: []`) + Rust-validated `open_release_page`. |
| **Prod Endpoint Override (`VELT_UPDATE_ENDPOINT`)** | **Mitigated** | Compiled out of release builds via `#[cfg(debug_assertions)]`. |
| **Credential Leak / Telemetry on Update Check** | **Mitigated** | Isolated `UpdateClient` (`User-Agent: Velt/{version}`) with zero vault access or device IDs. |
| **Symlink / Partial-Write / Tar Traversal** | **Mitigated** | `symlink_metadata()` check, `tar -tzf` leading-`/` and `..` check, same-dir `NamedTempFile` + `sync_all()` + atomic `persist()`. |
| **Half-Published Release Races** | **Mitigated** | CI creates `--draft` release, uploads all `velt_*` assets, uploads `latest.json` last, then flips `--draft=false`. |
| **Cryptographic Binary Signing (Minisign / Ed25519)** | **OPEN** | Self-update relies on HTTPS + GitHub host allowlist + SHA-256 in `velt_${VER}_checksums.txt` hosted on the same GitHub Release. A compromised GitHub token/release could tamper with both binary and checksums. |
| **OS Code Signing (Apple Developer ID & Authenticode)** | **OPEN** | Releases are unsigned; macOS & Windows remain `NotifyOnly` with guided manual upgrade instructions (Gatekeeper / SmartScreen warnings apply). |
| **CI Supply-Chain Hardening** | **PARTIAL** | Uses least-privilege top-level `contents: read`, `--locked`, `npm ci`, no `pull_request_target`; still triggers releases on every push to `master`, uses floating `@v4` action tags, and has no protected `release` environment. |

See [Open Backlog & Deferred Blueprints](../roadmap/backlog-and-deferred.md#1-code-signing-minisign-and-macos-notarization-playbook) for the complete Minisign key-management, Bridge-Version rotation, and Apple notarization procedures.
