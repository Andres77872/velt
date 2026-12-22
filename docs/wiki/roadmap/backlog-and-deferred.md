# Open Backlog & Deferred Blueprints

Consolidated inventory of **unimplemented roadmap features**, **preserved architectural blueprints**, and **tracked minor gaps** across packaging/signing, persistence, protocols, audio, and UI/UX.

> For the active Phases 0–4 Voice Call latency & Voice+Text integration roadmap, see [Voice Call Optimization & Voice+Text Integration](voice-call-optimization.md).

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
- **Other deferred ideas:** Settings export & full-conversation Markdown export; automatic oversized-image downscaling with chip indicator (currently rejects `> 4096 px` / `> 12 MP` / `> 6 MiB`); separate dev vs. prod vault namespaces; macOS `NSPanel` / Wayland Layer Shell escalation if ordinary windows regress on Spaces/overlays.

---

## 4. Minor Open Voice & Audio Gaps (Outside Call Optimization Plan)

1. **Voice Catalog UI (`ui/settings/tabs/voice.ts`):** Expose the `language` filter dropdown (currently hardcoded to `language: null` at line 364) and add a per-row 1-click Preview button.
2. **Expressive cues visual stripping (`ui/lib/markdown.ts`):** When `expressive_cues` is enabled on `drama-3`/`s3-pro`, strip `[warmly]`/`[sighs]` direction tags from rendered `#feed` bubbles while keeping them in Fish TTS input.
3. **Unused locale keys / error recovery:** Wire or prune unused voice keys (`voice.reconnect`, `voice.catalog_select`, `voice.ptt_default`), and consider adding a 1-click Reconnect CTA on fatal call errors (`ISS-13`).
4. **30-minute soak & hardware QA:** Run a formal 30-minute duplex Voice Call soak test and rapid start/stop/Bluetooth-HFP toggle audit across Linux, macOS, and Windows.

---

## 5. Minor Open UI/UX, Design System, and Accessibility Items

1. **Bug — Citation preview card breaks WCAG 1.4.13 (`ui/styles/feed.css:40`):** `.cite-card` sets `pointer-events: none`, preventing `pointerenter`/`pointerleave` in `ui/features/feed.ts:566-567` from firing so users cannot hover onto the tooltip without it dismissing after 160 ms.
2. **Bug — `flashCopied` rapid re-click (`ui/shell/status.ts:59-75`):** Clicking Copy again while `dataset.copied === "true"` captures `"Copied"` as `originalText`. Store the original label in `dataset.copyLabel` (or WeakMap metadata) before swapping.
3. **Bug — Hardcoded English ARIA label (`ui/shell/template.ts:69`):** `#voice-dock` has hardcoded `aria-label="Voice call"` instead of a localized `data-label` key.
4. **Missing ARIA attributes & announcements vs. Design System contract:**
   - `confirmAction` (`ui/lib/dom.ts:267`) lacks `role="alertdialog"`; `.turn-feedback.failure` (`feed.ts:324`) lacks `role="alert"`; `#context-notice` (`template.ts:59`) lacks `role="status"`; `.followups` (`feed.ts:291`) lacks `role="group"` / `aria-labelledby`.
   - Running steps `<summary>` (`feed.ts:241`) is not inside a polite live region, and `announce(t("app.reply_ready"))` (`composer.ts:247`) omits the source count.
5. **WCAG 1.4.11 non-text border contrast drift:** After the Variant C palette update, 6 controls dropped below 3.0:1 boundary contrast:
   - `.capabilities` (`ui/styles/settings-tabs.css:34`) lacks a `--control-subtle` border (`--bar` vs `--layer` = 1.06:1).
   - `.profile-picker` (`composer.css:58`), `.chip-button` (`composer.css:36`), `.suggestion` (`shell.css:32`), `.src-pill` (`feed.css:78`), and `.code-block` (`feed.css:22`) use `--border` (1.32:1–1.45:1) instead of `--control-subtle` (≥ 3.31:1).
   - Some compact voice controls (`voice.css`) sit at `24–32 px` height vs the `≥ 34 px` target guideline.
6. **Design system & i18n polish:**
   - Wire model-pill readiness dot (`.profile-picker::before` in `composer.css:60`) to switch from `--ok` to `--warn` when the selected connection has no API key.
   - Format step durations (`feed.ts:42-44`) via `Intl.NumberFormat` so Spanish shows `4,2 s` instead of `4.2 s`; use `--font-mono` + `tabular-nums` on `.dictation-timer` (`voice.css:56`).
   - Optionally convert Skills tab Enable/Disable button (`skills.ts:114`) to `role="switch"`, and wire or prune unused locale keys (`context.lines_one`, `context.lines_many`, `steps.show`, `steps.hide`, `citation.preview`, `key.complete`) and dead CSS (`.voice-dock-time`, `.cmd-thumb`).
   - Show live modifier preview (`Ctrl + Shift + …`) while holding keys in `GeneralTab` shortcut recorder (`ui/settings/tabs/general.ts:299`); guard `ToolsTab.renderToolsProfile` / `renderSearchKey` (`tools.ts:32,81`) with a generation check; align Spanish `error.vault_locked` wording (`locales/es.json:101`) verbatim with `"Usar solo en esta sesión"`.
   - Optional future enhancement: rounded transparent undecorated window (`16 px` corners on platforms supporting window transparency).
7. **Shortcut parser test coverage (`src-tauri/src/desktop/mod.rs`):** Expand `Shortcut::from_str` unit tests to cover every token/chord emitted by `ui/lib/dom.ts::captureShortcut` (including macOS `Control+Option+Space`, `Cmd+K`, arrows, and punctuation).
8. **Automated contrast / `axe-core` & manual assistive-tech QA:** Add a token-contrast verification script over `ui/styles/tokens.css` to `scripts/check.{sh,ps1}`, add Playwright + `axe-core` coverage (dark & light, `420 px` ES, `352×260` 200% zoom), and complete manual sign-off with Orca (Linux WebKitGTK), VoiceOver (macOS WKWebView), and NVDA/Narrator (Windows WebView2) — especially verifying `aria-activedescendant` announcements on `@`/`/` listboxes.
