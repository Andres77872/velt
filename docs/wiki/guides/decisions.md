# Architecture Decisions & Research

Consolidated record of Velt's key architectural decisions (ADRs), trade-offs, and the product/platform research that shaped them.

---

## Product & Market Research Context

Velt's interaction model drew on comparative analysis of desktop AI launchers and assistants:

| Reference | Key Observed Pattern | Applied in Velt |
| --- | --- | --- |
| **Raycast Quick AI** | Immediate launcher composer, short multi-turn thread, BYOK & custom compatible endpoints with per-model capability flags. | One-row launcher → expandable floating panel; BYOK + OpenAI-compatible profiles with explicit per-model capability flags. |
| **ChatGPT Desktop / Classic** | Global shortcut refocus/reopen, visible attached app context, distinct quick-query entry point. | Immediate `#question` focus on reveal; visible attachment/skill/clipboard chips right inside the composer. |
| **BoltAI** | Keyboard model switcher, optional search toggle near composer, credentials isolated in settings. | Composer profile picker & search toggle; API keys strictly isolated inside OS vaults via Settings. |
| **Vicinae / Anyrun / Handy** | Separating shortcut delivery from rendering; Wayland Layer Shell fragility across framework upgrades. | Standard Tauri window with XDG `GlobalShortcuts` portal + `velt --show` CLI handoff; ordinary-window baseline kept reliable across compositors. |

---

## ADR-01: Tauri v2 + Headless Rust Core (`velt-core`) + Vanilla TypeScript SPA

- **Context:** Needed a fast, low-memory, cross-platform floating assistant with native OS vaults, global shortcuts, audio DSP, and strict security boundaries.
- **Decision:** Split the backend into a GUI-free [`crates/velt-core`](../../../crates/velt-core/) library and a thin [`src-tauri`](../../../src-tauri/) host, paired with a zero-framework TypeScript frontend (`ui/`).
- **Rationale & Trade-offs:**
  - Headless `velt-core` enables fast CI checks (`./scripts/check.sh --core-only`) and 80+ unit/integration tests with mock HTTP/WS servers without needing display servers or audio libraries.
  - Platform WebViews keep binaries small compared to Electron while Rust owns all secrets, network I/O, session state, and audio.
  - Zero frontend framework avoids bundle churn and makes strict CSP (`style-src 'self'`, `DOMPurify` with `ALLOWED_ATTR: []`) trivial to audit.
  - Trade-off: WebKitGTK / WKWebView / WebView2 quirks (like WebKitGTK's image paste gap) must be handled explicitly.

---

## ADR-02: Temporary In-Memory Sessions With App-Owned Conversation Replay

- **Context:** Deciding whether to rely on provider-managed server threads (`previous_response_id`, Anthropic message threads) or local app-owned history, and whether v1 needed SQLite persistence.
- **Decision:** Keep authoritative conversation state in Rust RAM for the current process session (`SESSION_BYTES = 32 MiB`, `MAX_TURNS = 64`) and maintain **app-owned provider continuation items (`Replay`)** alongside the display transcript, sending `store: false` on OpenAI Responses.
- **Rationale & Trade-offs:**
  - Works offline for reading/drafting, keeps data ephemeral by default for privacy, and preserves exact dialect requirements (OpenAI `reasoning.encrypted_content`, Anthropic signed `thinking` + `tool_result` blocks, OpenRouter `reasoning_details`).
  - Claude's reasoning only goes back after the same instructions, tools and messages it was written after; otherwise Velt leaves it out. Anthropic recommends adding the change at the end of the chat instead, which keeps the reasoning, but only some models accept that and Velt doesn't probe which (ADR-03). Trade-off: after such a change Claude answers without its earlier reasoning until the chat goes back to how it was.
  - Deferring SQLite saved history avoided premature migration complexity while preserving a clean upgrade path (documented in [Open Backlog & Deferred Blueprints](../roadmap/backlog-and-deferred.md#2-sqlite-saved-conversation-history-deferred-blueprint)).

---

## ADR-03: Bounded Single-Tool Agent Loop & Manual Capability Checkboxes

- **Context:** Unrestricted multi-step agent loops create runaway cost/latency in a quick-question panel, and OpenAI-compatible endpoints vary wildly in vision/tool support.
- **Decision:**
  - Cap turns at **1 client tool call** and **2 normal model requests** (`ToolChoice::None` on synthesis with schemas retained; parallel tool calls disabled; +1 OpenRouter non-streaming recovery on empty stream).
  - Model capabilities (`vision`, `functions`, `hosted_search`, `vision_search`, `vision_functions`) are explicit user checkboxes per connection rather than automated synthetic multi-probe suites (`test_connection` sends a simple `"Reply with OK."`). Picking a model from the catalog fills them in with what the provider publishes or, for OpenAI, with a table of known families; the user can change them.
- **Rationale & Trade-offs:**
  - Predictable latency and cost ceiling (`ATTEMPT_TIME = 75 s`), zero accidental multi-probe API charges on connection save, and full compatibility with local/custom servers (`vLLM`, `Ollama`, proxies).
  - Trade-off: Users must enable the matching capability checkboxes for models whose provider states nothing, such as most compatible servers and OpenAI families missing from the table.
  - Attached text files are sent whole (up to 96 KiB each) instead of being read in parts through a tool: one call could not cover a long file, and it used up the only call of the turn. Trade-off: every question that carries them uses more tokens, and they may not fit in a small model.
  - Anthropic connections mark long texts (16 KiB or more in a message) for its five-minute prompt cache, since every question sends them again. The marks go on the texts and not on the whole chat, so that short chats cost the same as before. Trade-off: the first request costs 25% more for that text, which a second question within five minutes already makes up for and a single one does not.

---

## ADR-04: Default Global Shortcut Migrated to `Ctrl+Shift+Space`

- **Context:** Original v1 design specified `Ctrl+Alt+Space` / `Control+Option+Space`.
- **Decision:** Migrated default shortcut to **`Ctrl+Shift+Space`** (`SHORTCUT_REVISION = 1` in `crates/velt-core/src/config/mod.rs`).
- **Rationale:** `Control+Option+Space` collides directly with macOS VoiceOver's default activation command and conflicts with AltGr/international layouts on Linux and Windows.

---

## ADR-05: Cascaded Voice Architecture (Fish Audio + BYOK LLM) Over Native S2S

- **Context:** Choosing between integrating vendor-locked Native Speech-to-Speech APIs (OpenAI Realtime / Gemini Live) vs. a cascaded pipeline (Fish `transcribe-stream-2` + Velt's BYOK LLM + Fish `s3-pro` / `drama-3`).
- **Decision:** Standardize on the **Cascaded Fish Audio + BYOK LLM** architecture, optimized for sub-400 ms turnaround (see [Voice Call Optimization](../roadmap/voice-call-optimization.md)).
- **Rationale & Trade-offs:**
  - **100% BYOK LLM freedom:** Works identically across OpenAI, Anthropic, OpenRouter, and local/compatible servers without rewriting tool calling, Skills, attachments, or web citations per S2S vendor.
  - **~1/3 operating cost:** ~\$0.03–\$0.08/active min (Fish ASR \$0.16/hr + `s3-pro` \$15/1M bytes + cached text tokens) vs ~\$0.10–\$0.25+/min for native audio-token S2S sessions.
  - **Voice catalog:** Full access to Fish Audio licensed/community/cloned voices plus `s3-pro` and `drama-3`.
  - Trade-off: Loses native paralinguistic emotion detection from raw user speech; mitigated by optional `drama-3` expressive cues and Fish ASR backchannel awareness.

---

## ADR-06: Rust-Native Audio + Linux Runtime `libloading` (No WebView Audio, No `cpal` on Linux, No `rubato`)

- **Context:** Early audio design considered WebView `getUserMedia` and later specified `cpal` + `rubato` across all platforms.
- **Decision:**
  1. Run all audio capture, playback, and DSP natively in Rust (`sonora` WebRTC AEC3/NS/AGC2/HPF + `earshot` VAD) with 30 Hz 12-byte binary telemetry over `tauri::ipc::Channel`.
  2. On **Linux**, dynamically load `libpulse-simple.so.0` and `libpulse.so.0` at runtime via `libloading` instead of linking `cpal`/`libasound2-dev`/`libpulse-dev`.
  3. On **macOS & Windows**, use `cpal 0.18` with lightweight inline box-average/linear resampling (dropping `rubato`), letting `sonora`'s internal `PushSincResampler` handle the 24 kHz → 16 kHz AEC3 render reference.
- **Rationale & Trade-offs:**
  - Keeps `bundleMediaFramework: false` (no GStreamer bloat), satisfies strict CSP, gives deterministic render-tap access for AEC3, eliminates Linux `-dev` audio build dependencies, and prevents AppImage `libasound.so.2` breakage.
  - Trade-off: Linux `pa_simple` has a coarser render-tap backlog (`120 ms`) and `pa_simple_drain()` tail until Phase 4 migrates Linux Call Mode to async `libpulse.so.0` streams.

---

## ADR-07: Custom Zero-Plugin Rust SHA-256 Updater Over `tauri-plugin-updater` + Minisign (Current Phase)

- **Context:** Early auto-update plans (`Option A`) proposed `tauri-plugin-updater >= 2.12.0` + Minisign Ed25519 `.sig` files + `pkexec` `.deb` upgrades + notarized macOS self-updates.
- **Decision:** Implemented a **custom, zero-plugin Rust updater** (`crates/velt-core/src/update/` + `src-tauri/src/updater/`) verified by HTTPS + strict GitHub host/path allowlists + SHA-256 against `velt_${VER}_checksums.txt`, with atomic `SelfUpdate` on Linux AppImage & Quick Install and guided manual upgrade modals on unsigned macOS, Windows, and Linux `.deb`.
- **Rationale & Trade-offs:**
  - Shipped immediate cross-platform version detection, Linux rootless self-update (including Quick Install `~/.local/bin/velt` which `tauri-plugin-updater` does not support), and clear Windows/macOS manual upgrade UX with zero signing-key ceremony or contributor build friction (`strip = true` unchanged, `createUpdaterArtifacts` unused).
  - Keeps zero `updater:*` / `process:*` WebView capabilities.
  - **Known trade-off (open security item):** SHA-256 hosted alongside binaries on GitHub Releases does not protect against a compromised GitHub account/CI signing both asset and `checksums.txt`, and unsigned macOS/Windows binaries cannot safely self-update without Gatekeeper/SmartScreen/Keychain ACL regressions. Upgrading to Minisign + OS code signing remains tracked in [Open Backlog & Deferred Blueprints](../roadmap/backlog-and-deferred.md#1-code-signing-minisign-and-macos-notarization-playbook).
