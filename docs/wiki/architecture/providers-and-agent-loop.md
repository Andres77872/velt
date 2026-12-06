# Providers, Tools & Agent Loop

This page documents Velt's inference adapters, bounded turn execution loop, attachments/image processing, web search connectors, `SKILL.md` skills system, and conversation replay rules in [`crates/velt-core/`](../../../crates/velt-core/).

---

## 1. Inference Providers & Wire Dialects

Configured per profile in [`crates/velt-core/src/config/profile.rs`](../../../crates/velt-core/src/config/profile.rs) (up to **32 profiles** in `settings.json`) and serialized in [`crates/velt-core/src/provider/`](../../../crates/velt-core/src/provider/).

| Provider (`Provider`) | Endpoint | Dialect (`Dialect`) | Auth & Headers | Key Wire Details |
| --- | --- | --- | --- | --- |
| **`open_ai`** | `https://api.openai.com/v1/responses` | `Responses` | `Authorization: Bearer <key>` | `store: false`, `include: ["reasoning.encrypted_content"]`, `max_output_tokens: 4096`, `parallel_tool_calls: false`; hosted search `{"type": "web_search"}` with `max_tool_calls: 1`. |
| **`anthropic`** | `https://api.anthropic.com/v1/messages` | `Messages` | `x-api-key` / Bearer (`anthropic-version: 2026-10-21`, optional `anthropic-workspace-id`) | `max_tokens: 4096`, `disable_parallel_tool_use: true`; omits `temperature`/`top_p`/`top_k` (per `2026-10-21` sampling restrictions); hosted search `web_search_20250305` with `max_uses: 1`. |
| **`open_router`** | `https://openrouter.ai/api/v1/chat/completions` | `ChatCompletions` | `Authorization: Bearer <key>` + `http-referer: https://github.com/Andres77872/velt`, `x-title: Velt` | `parallel_tool_calls: false`; coalesces streamed `reasoning_details` deltas; automatic non-streaming fallback if SSE closes empty. |
| **`compatible`** | User HTTPS base URL *(HTTP allowed only for loopback or `Auth::None`)* | `ChatCompletions` or `Responses` | `Bearer`, custom `Header` *(blocks reserved headers/prefixes)*, or `None` | Preserves URL path prefixes; supports `stream: false` toggle for non-SSE servers. |

### Model Catalog & Connection Probing

- **Dynamic model catalog (`list_models`):** Queries `GET <base>/models` (`limit=1000` on Anthropic, capped at 2,048 returned model IDs, 6 s timeout). Reuses stored/session credentials read-only only when `profile.id == draft.id && profile.binding() == draft.binding()`.
- **Connection test (`test_connection` / `test_connection_draft` in `session/probe.rs`):** Sends a minimal `"Reply with OK."` request against the saved or draft profile using the same strict route-binding rule. Model capabilities (`vision`, `functions`, `hosted_search`, `vision_search`, `vision_functions`) are explicit user checkboxes in Settings → Connections rather than synthetic multi-probe guesses.

---

## 2. Bounded Agent Loop & Turn Execution

Implemented in [`crates/velt-core/src/session/plan.rs`](../../../crates/velt-core/src/session/plan.rs), [`runner.rs`](../../../crates/velt-core/src/session/runner.rs), and [`tools.rs`](../../../crates/velt-core/src/session/tools.rs).

```mermaid
flowchart LR
    Ask["Ask / Retry\n(Freeze draft, attachments, skill, route)"] --> Plan["Plan Tools\n(Intersect permissions x capabilities x credentials)"]
    Plan --> Req1["Model Request 1\n(ToolChoice::Auto, parallel disabled)"]
    Req1 -->|"Final answer"| Finish["Commit Turn & Replay\n(+ optional async follow-ups)"]
    Req1 -->|"Anthropic pause_turn"| Req2["Model Request 2\n(counts against budget)"]
    Req1 -->|"1 client tool call\n(search_web or read_attachment)"| Exec["Rust Executes Tool\n(bounded excerpt / search evidence)"]
    Exec --> Reset["Reset preamble\n(TurnLifecycle::AnswerReset)"]
    Reset --> Req2Synth["Model Request 2\n(ToolChoice::None, schemas retained)"]
    Req2Synth --> Finish
    Req1 -.->|"OpenRouter empty SSE only"| Fallback["+1 Non-Streaming Recovery Request"]
    Fallback --> Finish
```

### Hard Turn Budgets & Invariants

| Constant / Rule | Value | Source |
| --- | --- | --- |
| **Client tool calls per turn** | Max **1** (`validate_call` rejects batched/parallel calls) | `session/tools.rs` |
| **Model requests per turn** | Max **2** normal requests (Anthropic `pause_turn` counts toward budget) + at most **1** non-streaming OpenRouter empty-stream recovery | `session/runner.rs` |
| **Synthesis pass** | Always sets `ToolChoice::None` while keeping tool schemas in the request so models interpret tool results reliably | `provider/request.rs` |
| **Attempt & HTTP timeouts** | `ATTEMPT_TIME = 75 s`, HTTP `connect_timeout = 8 s`, `read_timeout = 30 s`, `redirect::Policy::none()` | `http.rs`, `session/types.rs` |
| **Message & stream caps** | `MAX_QUESTION = 16 KiB`, `MAX_ANSWER = 256 KiB`, `MAX_REPLY_BYTES = 4 MiB`, `MAX_STEPS = 12` | `session/types.rs` |
| **Session & replay budgets** | `SESSION_BYTES = 32 MiB`, `REPLAY_BYTES = 10 MiB`, `REPLAY_TEXT_BYTES = 192 KiB`, `MAX_TURNS = 64` | `session/types.rs` |
| **Opt-in follow-ups** | 1 extra non-streaming, tool-free request (`FOLLOW_UP_TIME = 15 s`) after completion; skipped in `voice_mode` | `session/follow_ups.rs` |

### App-Owned Conversation Replay

Velt keeps both a **display transcript** (`Turn` structs with steps, citations, and answer text) and ordered provider **continuation items** (`Replay`):

- **OpenAI Responses:** Sends `store: false` and replays accepted inputs + ordered `output` items including `reasoning.encrypted_content` and `function_call_output`.
- **Anthropic Messages:** Replays exact `messages` turns preserving signed `thinking` blocks, exact assistant blocks, and paired `tool_result` user messages.
- **Chat Completions / OpenRouter:** Replays `messages` including assistant tool calls, matching tool messages, and coalesced `reasoning_details`.
- **Route lock (`Profile::same_route`):** Follow-ups and retries require the same profile route (provider, base URL, dialect, model, workspace/header binding). Changing routes keeps the old transcript readable and prompts a fresh chat.
- **Voice lifecycle broadcast:** `runner.rs` publishes `TurnLifecycle` events (`Started`, `Delta`, `ToolStarted`, `AnswerReset`, `Complete`, `Stopped`, `Failed`) over a `broadcast::channel(2048)` consumed by the Voice Call orchestrator.

---

## 3. Built-In Tools & Web Search Connectors

Tools are dispatched only when the **intersection** of profile capabilities, per-profile tool settings (Settings → Tools), available credentials, and turn resources allows them:

### `read_attachment` (`session/tools.rs`)
- Enabled only when the active turn includes text attachments exceeding `INLINE_TEXT_BYTES` (`8 KiB`).
- Reads bounded line slices from the in-memory attachment snapshot: max **200 lines** and **16 KiB** per call. Never reads arbitrary filesystem paths.

### Web Search (`crates/velt-core/src/search.rs` & Hosted Search)

**Routing order (`SearchPreference`):**
- **`automatic`:** Uses hosted OpenAI or Anthropic search when the active profile supports and allows it; otherwise falls back to Brave Search if a Brave key is configured and function calling is enabled.
- **Explicit provider (`brave`, `serper`, `exa`, `tavily`):** Exposes the client `search_web` tool when function calling is enabled and a saved/session key exists for that provider.

| Connector | Endpoint | Auth Header | Request Parameters |
| --- | --- | --- | --- |
| **Brave Search** | `POST https://api.search.brave.com/res/v1/llm/context` | `x-subscription-token` (`api-version: 2026-07-31`) | `maximum_number_of_urls: 5`, `maximum_number_of_tokens: 1800` |
| **Serper.dev** | `POST https://google.serper.dev/search` | `x-api-key` | `num: 5` |
| **Exa** | `POST https://api.exa.ai/search` | `x-api-key` | `type: "lite"`, `numResults: 5`, `contents.highlights.maxCharacters: 1600` |
| **Tavily** | `POST https://api.tavily.com/search` | `Authorization: Bearer` | `search_depth: "basic"`, `max_results: 5`, `auto_parameters`/`include_answer`/`include_raw_content: false` |

**Search bounds:** Query `<= 600` chars / `<= 75` words, `SEARCH_TIMEOUT = 12 s`, `MAX_RESPONSE_BYTES = 1 MiB`, `MAX_RESULTS = 5`, `MAX_EXCERPT_BYTES = 3000`, UI snippet `<= 240` chars (`MIN_SENTENCE_CHARS = 120`). Citations map back to normalized `[S1]`–`[S5]` source entries with validated `http://`/`https://` URLs.

---

## 4. Attachments & Image Pipeline

Implemented in [`crates/velt-core/src/attachments.rs`](../../../crates/velt-core/src/attachments.rs) and [`src-tauri/src/commands/attachments.rs`](../../../src-tauri/src/commands/attachments.rs):

- **Limits:** `MAX_ATTACHMENTS = 4`, `MAX_IMPORT_BYTES = 16 MiB` per file, `MAX_TURN_BYTES = 6 MiB` combined per turn, `INLINE_TEXT_BYTES = 8 KiB`, `MAX_TEXT_BYTES = 96 KiB`, `MAX_PIXELS = 12,000,000` (12 MP), `MAX_EDGE = 4096 px`.
- **Image normalization:** Accepts PNG, JPEG, and WebP. Decodes, applies EXIF orientation, strips metadata, re-encodes JPEG at quality 90 or PNG/WebP as PNG, rejects images exceeding pixel/edge/size bounds (does not silently downscale), and generates a `192×144` PNG thumbnail data URL for the UI chip.
- **Deduplication & lightbox:** `unique_attachment_name()` (`session/types.rs`) disambiguates colliding names (`Screenshot`, `Screenshot 2`, `file (2).ext`). Full-resolution image bytes remain in Rust RAM and are fetched on demand via raw binary `get_attachment_image` into a short-lived `blob:` URL revoked when the lightbox closes.

---

## 5. Markdown Skills (`SKILL.md`)

Implemented in [`crates/velt-core/src/skills.rs`](../../../crates/velt-core/src/skills.rs) and [`src-tauri/src/commands/skills.rs`](../../../src-tauri/src/commands/skills.rs):

- **Storage layout:** User skills live under `<app_local_data_dir>/skills/<name>/SKILL.md` with optional reference files under `<name>/references/<file>.md`. *(There are no bundled/built-in skills today; all skills are user-managed with bare directory names.)*
- **Naming & validation:**
  - Skill names: `1..=64` ASCII `[a-z0-9-]+`, rejecting Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`9`, `LPT1`–`9`).
  - Frontmatter parsed via `serde-saphyr` with strict DoS budgets (`max_aliases: 0`, `max_anchors: 0`, `max_depth: 8`, `max_nodes: 128`, frontmatter `<= 8192 B`, description `<= 1024` chars).
  - Size & count bounds: `MAX_SKILL = 24 KiB`, `MAX_REFERENCE = 12 KiB`, `MAX_CONTEXT = 32 KiB`, `MAX_REFERENCES = 12`.
  - Symlink rejection via `symlink_metadata()` on every directory and file read/delete; SHA-256 revision checking prevents silent clobbering (`error.skill_changed`).
- **Lifecycle & turn freezing:** Full CRUD (create, edit in Structured/Raw modes, duplicate, enable/disable, single-file `.md` import, export, delete, add/remove references). When a turn is sent with an active skill, its body and chosen references are frozen into the turn's input context; retrying a turn whose skill was deleted returns `error.retry_skill_deleted`. *(Note: invalid skill files on disk are currently omitted from `Skills::list()`.)*
