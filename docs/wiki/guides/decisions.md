# Architecture Decisions & Research

Consolidated record of Velt's key architectural decisions (ADRs), trade-offs, and the product/platform research that shaped them.

---

## Product & Market Research Context

Velt's interaction model drew on comparative analysis of desktop AI launchers and assistants:

| Reference | Key Observed Pattern | Applied in Velt |
| --- | --- | --- |
| **Raycast Quick AI** | Immediate launcher composer, short multi-turn thread, BYOK & custom compatible endpoints with per-model capability flags. | One-row launcher → expandable floating panel; BYOK + OpenAI-compatible profiles with explicit per-model capability flags. |
| **ChatGPT Desktop / Classic** | Global shortcut refocus/reopen, visible attached app context, distinct quick-query entry point. | Immediate editor focus on reveal; visible attachment/skill/clipboard chips right inside the composer. |
| **BoltAI** | Keyboard model switcher, optional search toggle near composer, credentials isolated in settings. | Composer profile picker & search toggle; API keys strictly isolated inside OS vaults via Settings. |
| **Vicinae / Anyrun / Handy** | Separating shortcut delivery from rendering; Wayland Layer Shell fragility across framework upgrades. | Standard GPUI window with XDG `GlobalShortcuts` portal + `velt --show` CLI handoff; ordinary-window baseline kept reliable across compositors. |

---

## ADR-01 · One Rust workspace with GPUI and GPUI Kit

Velt ships a single desktop interface across Linux, Windows and macOS. [The application](../../../native/) owns windows, keyboard handling, menus and the view state. [velt-desktop](../../../crates/velt-desktop/) provides the audio runtime, update service and vault implementations. [velt-core](../../../crates/velt-core/) owns profile validation, the conversation, provider protocols and persisted formats.

The original executable name and OS application ID keep existing installations on their normal profile. Downloads named `velt-gpui` select the independent profile used by the earlier prototype. Both use the same renderer. Windows builds an additional portable variant to keep storage next to the executable even after a rename.

The [migration record](../../281226_interfaz_nativa_velt/MIGRACION_GPUI.md) covers observed memory use, launch and focus timings, end-to-end checks and the remaining platform validation. The trade-offs include larger standalone binaries, a working GPU driver requirement and platform-specific code for installers and desktop behavior.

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

## ADR-05 · Cascaded calls by default and Live 3 by explicit choice

The default route combines Fish recognition, the selected language model and Fish speech synthesis. The experimental Live 3 option uses Fish Duplex. It has different billing and conversation semantics. The [voice guide](../architecture/voice-and-audio.md) and the [Live 3 experiments](../../281226_interfaz_nativa_velt/LIVE3.md) document this boundary. Interrupting playback should keep capture and the call connected.

## ADR-06 · Audio stays in the desktop service

The panel reads the latest voice state and meters through [Engine](../../../native/src/engine.rs). It does not copy the whole transcript for each meter update. Capture, playback, interruption, DSP and transport lifetimes belong to the [audio service](../../../crates/velt-desktop/src/audio/). Linux loads the PulseAudio libraries dynamically. Windows and macOS use native audio backends through CPAL.

## ADR-07 · Preserve release names, profile separation and upgrade paths

The [workflow](../../../.github/workflows/release.yml) creates the same named downloads for installed clients. The standard client checks the matching file under `assets.velt`. The compatibility client checks `assets.gpui` and supports the legacy Linux field. A standard build cannot offer an older web package just because its version is higher.

Writable AppImages and supported per-user Linux installs can update in place. The other packages use manual upgrades. The release process enforces HTTPS, allowed download locations and SHA-256 checksums. These checks depend on the integrity of the release account and build workflow. The [release guide](../architecture/updates-and-releases.md) covers platform signing status and rollback.
