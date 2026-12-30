# Open Backlog & Deferred Blueprints

> **Historical backlog.** This preserves previous proposals, including the former web host and draft signing plan. The original paths and commands below are historical references. Use the current [release guide](../architecture/updates-and-releases.md), [voice guide](../architecture/voice-and-audio.md) and [migration record](../../281226_interfaz_nativa_velt/MIGRACION_GPUI.md) for the native application.

---

## 1. Code Signing, Minisign, and macOS Notarization Playbook

Currently, Velt ships unsigned binaries verified by SHA-256 checksums ([Updates & Releases](../architecture/updates-and-releases.md)). When ready to upgrade from SHA-256 to cryptographic update verification and signed OS installers, preserve these exact requirements and traps:

### 1.1 Cryptographic Update Signing (Minisign Ed25519)
- **Key generation & storage:** Generate passphrase-protected Minisign keypair offline (`npm run tauri -- signer generate -- -w ~/.tauri/velt-release.key`, ≥ 24-char passphrase). Keep offline backup in an encrypted vault; store `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` inside a **GitHub Protected Environment (`release`)** restricted to `master` / release tags (never exposed to PRs). `.gitignore` already blocks `*.key` and `*.p12`.
- **Mandatory post-rename signing trap:** Minisign `.sig` files embed a signed `trusted comment: file:<basename>`. Always sign artifacts **after** renaming to their final hosted GitHub Release filenames (`velt_${VER}_...`), never before.
- **Preserve contributor local builds:** Keep `bundle.createUpdaterArtifacts: false` in checked-in `src-tauri/tauri.conf.json` and enable it dynamically via `--config` only in CI (or an opt-in `--sign-updater` flag in `scripts/build.sh`).
- **Linux `bundle_type()` trap:** If migrating to `tauri-plugin-updater` or calling `tauri::utils::platform::bundle_type()`, change `Cargo.toml` `strip = true` → `strip = "debuginfo"` so `__TAURI_BUNDLE_TYPE` is preserved, and assert it in CI.
- **Key rotation (Bridge-Version pattern):** Because a single public key is embedded at compile time:
  1. Generate Key B offline.
  2. Ship a **Bridge Release** (`vX.Y.0`) embedding **Key B** in the client, **signed with Key A**.
  3. Ship `vX.Y+1.0` signed with **Key B**. Stragglers who skipped the bridge release see a clear fallback link to GitHub Releases.
  4. On **emergency revocation (Key A compromise)**, do **not** sign a bridge release with Key A; ship exclusively with Key B and publish a Security Advisory instructing reinstall.

### 1.2 Apple Developer ID Signing & Notarization (Enables macOS `SelfUpdate`)
- **Required secrets (in protected `release` environment):** `APPLE_CERTIFICATE` (base64 `.p12`), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_API_KEY` (`.p8` App Store Connect API key — preferred over Apple ID + app-specific password), `APPLE_API_KEY_ID`, `APPLE_API_ISSUER`, `APPLE_TEAM_ID`.
- **Ephemeral CI keychain ACL rule:** When invoking `codesign` manually in CI, run `security set-key-partition-list -S apple-tool:,apple: -s -k "$KEYCHAIN_PASS" "$KEYCHAIN_PATH"` to prevent interactive Keychain hangs on headless runners.
- **Hardened Runtime entitlements (`src-tauri/Entitlements.plist`):** Currently contains only `com.apple.security.device.audio-input`. Add `com.apple.security.network.client` (and evaluate whether `allow-jit` / `allow-unsigned-executable-memory` can stay omitted since WKWebView runs JS in `WebContent`).
- **Keychain ACL preservation:** Keep `CFBundleIdentifier` (`io.velt.desktop`) and `APPLE_TEAM_ID` constant across releases so macOS Keychain items (`src-tauri/src/vault.rs`) don't re-prompt after in-place `.app` upgrades.
- **Mandatory CI gates before archiving:**
  ```bash
  codesign --verify --deep --strict --verbose=2 "$app_dir"
  spctl --assess --type execute --verbose=2 "$app_dir"
  xcrun stapler validate "$app_dir"
  ```
- **Archive compatibility:** Publish root-level `Velt.app` updater archives (`*.app.tar.gz`) *alongside* `scripts/install.sh`'s wrapped `velt_${VER}_darwin_${ARCH}.tar.gz` — never rename or drop `install.sh` assets.

### 1.3 Other Open Updater & CI Items
- **Windows Authenticode signing** (eliminates SmartScreen warnings and enables NSIS in-app `SelfUpdate`).
- **CI/CD hardening:** Split lightweight PR/push checks into `.github/workflows/ci.yml` and switch `release.yml` to explicit `workflow_dispatch` / tags; pin GitHub Actions to commit SHAs; gate signing jobs behind `environment: release`.
- **Updater polish & cleanup:**
  - Call `handle.state::<ManagedAudio>().shutdown(handle)` and close the Wayland `GlobalShortcuts` portal inside `UpdaterService::restart()` (`src-tauri/src/updater/mod.rs`) before `request_restart()`.
  - Display `last_checked_at` ("Last checked …") in Settings → General `#updates-section` (`ui/settings/tabs/general.ts`) and expose `get_update_state` in `ui/ipc/commands.ts` if needed.
  - Evaluate Linux `.deb` elevated upgrade (`pkexec dpkg -i`), managed-package detection (`FLATPAK_ID`, `SNAP`, Homebrew), beta/prerelease channels, and staged rollouts.

---

## 2. SQLite Saved Conversation History (Deferred Blueprint)

Conversations currently live in Rust RAM only. When adding opt-in persistent history:

- **Engine & path:** `rusqlite` storing `history/conversations.sqlite3` under `app_local_data_dir()` (`~/.local/share/io.velt.desktop/`, `~/Library/Application Support/io.velt.desktop/`, `%LOCALAPPDATA%\io.velt.desktop\`), accessed via a single blocking writer connection with `PRAGMA foreign_keys = ON`.
- **Starting `STRICT` schema (already exercised in temp-DB tests during v1 design):**

```sql
PRAGMA foreign_keys = ON;
BEGIN IMMEDIATE;

CREATE TABLE conversations (
    id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL,
    route_revision INTEGER NOT NULL CHECK (route_revision >= 1),
    model_id TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE turns (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL CHECK (ordinal >= 0),
    attempt_id TEXT NOT NULL UNIQUE,
    state TEXT NOT NULL CHECK (state IN ('running', 'complete', 'stopped', 'failed', 'interrupted')),
    question TEXT NOT NULL,
    answer TEXT NOT NULL DEFAULT '',
    UNIQUE (conversation_id, ordinal)
) STRICT;

CREATE UNIQUE INDEX one_active_turn
    ON turns (conversation_id) WHERE state = 'running';

CREATE TABLE continuation_items (
    turn_id TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL CHECK (ordinal >= 0),
    payload_json TEXT NOT NULL CHECK (json_valid(payload_json)),
    PRIMARY KEY (turn_id, ordinal)
) STRICT;

PRAGMA user_version = 1;
COMMIT;
```

- **Crash-recovery lifecycle:** Record `running` turn before HTTP dispatch; accumulate streaming deltas in RAM (never write per token); atomically commit `complete` + `continuation_items` on finish; on startup (after acquiring single-instance lock), mark any leftover `running` attempts as `interrupted` without auto-retrying.
- **Claude's reasoning in a saved chat:** Store with each turn how its request opened (`Opening`: instructions, tools and first turn). Claude's reasoning only goes back after the same, and an update of Velt can change the instructions of a chat that is already saved.
- **Attachments, backups & security:** Add a dedicated app-owned attachment table gated on retention policy; export live databases via SQLite's online backup API (especially under WAL); keep key refs and opaque replay items out of user Markdown exports; evaluate SQLCipher with a vault-stored key if app-level encryption at rest is required.

---

## 3. Deferred Core & Desktop Features

- **Login launch / autostart:** Add `tauri-plugin-autostart` + Settings → General toggle (starts with `--background`).
- **Future MCP client boundary:** Support Streamable HTTP MCP servers (OAuth 2.1 + PKCE + RFC 8252 loopback redirect) and local `stdio` servers with isolated environment variables (never inheriting inference/search/Fish keys) and per-profile tool approvals.
- **Diagnostics & observability:** Capture provider `x-request-id`, token usage (`input_tokens`, `output_tokens`, cached tokens), and request durations for debugging without logging prompts or secrets.
- **OpenAI consulted sources:** Evaluate adding `web_search_call.action.sources` to OpenAI Responses `include` alongside `reasoning.encrypted_content`.
- **Skills enhancements:** Optional bundled skills (`resource_dir()/skills/` with source-qualified IDs), displaying validation errors for malformed skill files instead of silently omitting them from `Skills::list()`, folder-bundle import, and revision-conflict diff/review UI on `error.skill_changed`.
- **Other deferred ideas** include settings export, exporting a full conversation, separate vault namespaces for development and production, and native window alternatives for macOS and Wayland. The working tree exports one reviewed exchange and can scale an oversized source image within bounded import limits.

---

## 4. Minor Open Voice & Audio Gaps (Outside Call Optimization Plan)

1. **Voice Catalog UI (`ui/settings/tabs/voice.ts`):** Expose the `language` filter dropdown (currently hardcoded to `language: null` at line 364) and add a per-row 1-click Preview button.
2. **Expressive cues visual stripping (`ui/lib/markdown.ts`):** When `expressive_cues` is enabled on `drama-3`/`s3-pro`, strip `[warmly]`/`[sighs]` direction tags from rendered `#feed` bubbles while keeping them in Fish TTS input.
3. **Unused locale keys / error recovery:** Wire or prune unused voice keys (`voice.reconnect`, `voice.catalog_select`, `voice.ptt_default`), and consider adding a 1-click Reconnect CTA on fatal call errors (`ISS-13`).
4. **30-minute soak & hardware QA:** Run a formal 30-minute duplex Voice Call soak test and rapid start/stop/Bluetooth-HFP toggle audit across Linux, macOS, and Windows.

---

## 5. Minor Open UI/UX, Design System, and Accessibility Items

1. **Citation previews** still need a live search with sources. Check movement from a reference to its preview, Escape, focus and target size. The earlier observation about pointer events in the stylesheet has no confirmation from a live search in the current build.
2. **Resolved in the working tree** — Copy actions now keep a stable accessible name. A second activation restarts the visual timer. The missing-key indicator uses text and an icon. See [the reliability checks](../../211226_auditoria_ux_velt/FASE_1.md).
3. **Localized in the working tree** — `#voice-dock` uses a localized label. Confirm call controls with real audio and assistive technology.
4. **Missing ARIA attributes & announcements vs. Design System contract:**
   - Check errors and context notices with assistive technology. The related questions now form a named group.
   - Completion announces the F6 reading path. Verify source counts with real search results. See [native access checks](../../211226_auditoria_ux_velt/FASE_2.md).
5. **Control boundaries** use `--control-subtle` on capabilities, connection selection, composer chips, suggestions and code blocks. Measured against surface, bar and layer, the minimum contrast is 3.31∶1 in light mode and 3.89∶1 in dark mode. See the [native continuity checks](../../211226_auditoria_ux_velt/FASE_4.md).
   - The sources pill and citation targets still need verification against actual search results.
   - Some compact voice controls (`voice.css`) sit at `24–32 px` height vs the `≥ 34 px` target guideline.
6. **Design system & i18n polish:**
   - Step durations and voice labels follow the interface language. Check the dictation timer with live audio.
   - Optionally convert Skills tab Enable/Disable button (`skills.ts:114`) to `role="switch"`, and wire or prune unused locale keys (`context.lines_one`, `context.lines_many`, `steps.show`, `steps.hide`, `citation.preview`, `key.complete`) and dead CSS (`.voice-dock-time`, `.cmd-thumb`).
   - Show live modifier preview (`Ctrl + Shift + …`) while holding keys in `GeneralTab` shortcut recorder (`ui/settings/tabs/general.ts:299`); guard `ToolsTab.renderToolsProfile` / `renderSearchKey` (`tools.ts:32,81`) with a generation check; align Spanish `error.vault_locked` wording (`locales/es.json:101`) verbatim with `"Usar solo en esta sesión"`.
   - Optional future enhancement: rounded transparent undecorated window (`16 px` corners on platforms supporting window transparency).
7. **Shortcut parser test coverage (`src-tauri/src/desktop/mod.rs`):** Expand `Shortcut::from_str` unit tests to cover every token/chord emitted by `ui/lib/dom.ts::captureShortcut` (including macOS `Control+Option+Space`, `Cmd+K`, arrows, and punctuation).
8. **Accessibility verification** now includes local axe-core measurements and Orca checks for menus, completion and F6 in Linux WebKitGTK. Repository automation, live citations, participant testing, VoiceOver on macOS and NVDA or Narrator on Windows remain open.
