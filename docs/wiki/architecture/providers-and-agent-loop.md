# Providers, Tools & Agent Loop

This page documents Velt's inference adapters, bounded turn execution loop, attachments/image processing, web search connectors, `SKILL.md` skills system, and conversation replay rules in [`crates/velt-core/`](../../../crates/velt-core/).

---

## 1. Inference Providers & Wire Dialects

Configured per profile in [`crates/velt-core/src/config/profile.rs`](../../../crates/velt-core/src/config/profile.rs) (up to **32 profiles** in `settings.json`) and serialized in [`crates/velt-core/src/provider/`](../../../crates/velt-core/src/provider/).

| Provider (`Provider`) | Endpoint | Dialect (`Dialect`) | Auth & Headers | Key Wire Details |
| --- | --- | --- | --- | --- |
| **`open_ai`** | `https://api.openai.com/v1/responses` | `Responses` | `Authorization: Bearer <key>` | `store: false`, `include: ["reasoning.encrypted_content"]`, `max_output_tokens: 4096`, `parallel_tool_calls: false`; hosted search `{"type": "web_search"}` with `max_tool_calls: 1`. |
| **`anthropic`** | `https://api.anthropic.com/v1/messages` | `Messages` | `x-api-key` / Bearer (`anthropic-version: 2026-10-21`, optional `anthropic-workspace-id`) | `max_tokens: 4096`, `disable_parallel_tool_use: true`; omits `temperature`/`top_p`/`top_k` (per `2026-10-21` sampling restrictions); hosted search `web_search_20250305` with `max_uses: 1`; long texts marked for the prompt cache (see [§4](#4-attachments--image-pipeline)). |
| **`open_router`** | `https://openrouter.ai/api/v1/chat/completions` | `ChatCompletions` | `Authorization: Bearer <key>` + `http-referer: https://github.com/Andres77872/velt`, `x-title: Velt` | `parallel_tool_calls: false`; coalesces streamed `reasoning_details` deltas; automatic non-streaming fallback if SSE closes empty. |
| **`compatible`** | User HTTPS base URL *(HTTP allowed only for loopback or `Auth::None`)* | `ChatCompletions` or `Responses` | `Bearer`, custom `Header` *(blocks reserved headers/prefixes)*, or `None` | Preserves URL path prefixes; supports `stream: false` toggle for non-SSE servers. |

### Model Catalog & Connection Probing

- **Dynamic model catalog (`list_models`):** Queries `GET <base>/models` (`limit=1000` on Anthropic, capped at 2,048 returned model IDs, 6 s timeout). Reuses stored/session credentials read-only only when `profile.id == draft.id && profile.binding() == draft.binding()`. A failure returns its cause (key refused, missing or unreadable, no network, timeout, no such endpoint) instead of an empty list.
- **Model capabilities (`ModelSupport` in `provider/catalog.rs`):** Each catalog entry carries what is stated about `vision`, `functions` and `hosted_search`, and nothing where nothing is stated. Anthropic publishes it in `capabilities`; OpenRouter, and compatible servers that copy it, in `architecture.input_modalities` and `supported_parameters`. OpenAI lists only IDs, so a table of known families stands in, and a new family needs an entry there.
- **Connection test (`test_connection` / `test_connection_draft` in `session/probe.rs`):** Sends a minimal `"Reply with OK."` request against the saved or draft profile using the same strict route-binding rule. The five capability checkboxes in Settings → Connections (`vision`, `functions`, `hosted_search`, `vision_search`, `vision_functions`) decide what a turn may use. Picking a catalog model fills them in and the user can change them; Velt never probes a model to guess them.

---

## 2. Bounded Agent Loop & Turn Execution

Implemented in [`crates/velt-core/src/session/plan.rs`](../../../crates/velt-core/src/session/plan.rs), [`runner.rs`](../../../crates/velt-core/src/session/runner.rs), and [`tools.rs`](../../../crates/velt-core/src/session/tools.rs).

```mermaid
flowchart LR
    Ask["Ask / Retry\n(Freeze draft, attachments, skill, route)"] --> Plan["Plan Tools\n(Intersect permissions x capabilities x credentials)"]
    Plan --> Req1["Model Request 1\n(ToolChoice::Auto, parallel disabled)"]
    Req1 -->|"Final answer"| Finish["Commit Turn & Replay\n(+ optional async follow-ups)"]
    Req1 -->|"Voice only, end_call"| Farewell["Commit farewell and close this call after playback"]
    Req1 -->|"Anthropic pause_turn"| Req2["Model Request 2\n(counts against budget)"]
    Req1 -->|"1 client tool call\n(search_web)"| Exec["Rust Executes Tool\n(search evidence)"]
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
| **Message & stream caps** | `MAX_QUESTION = 16,000 characters` (pasted text apart), `MAX_ANSWER = 256 KiB`, `MAX_REPLY_BYTES = 4 MiB`, `MAX_STEPS = 12` | `session/types.rs` |
| **Session & replay budgets** | `SESSION_BYTES = 32 MiB`, `REPLAY_BYTES = 10 MiB`, `REPLAY_SENT_BYTES = 448 KiB` (text the user sent: typed, pasted and from files), `REPLAY_TEXT_BYTES = 192 KiB` (answers, skills and web evidence), `MAX_TURNS = 64` | `session/types.rs` |
| **Opt-in follow-ups** | 1 extra non-streaming, tool-free request (`FOLLOW_UP_TIME = 15 s`) after completion; skipped in `voice_mode` | `session/follow_ups.rs` |

### App-Owned Conversation Replay

Velt keeps both a **display transcript** (`Turn` structs with steps, citations, and answer text) and ordered provider **continuation items** (`Replay`):

- **OpenAI Responses:** Sends `store: false` and replays accepted inputs + ordered `output` items including `reasoning.encrypted_content` and `function_call_output`.
- **Anthropic Messages:** Replays exact `messages` turns preserving signed `thinking` blocks, exact assistant blocks, and paired `tool_result` user messages. Web evidence goes in a block of its own after the question.
- **Chat Completions / OpenRouter:** Replays `messages` including assistant tool calls, matching tool messages, and coalesced `reasoning_details`.
- **When Claude's reasoning is left out:** Claude ties its reasoning to the instructions, the tools and everything said before it. If any of that changed, its newer models refuse the whole request with a 400 ([preserved thinking](https://platform.claude.com/docs/en/build-with-claude/preserved-thinking)). So each `Replay` records how the request for its answer opened: instructions, tools and first turn (`Opening` in `session/types.rs`). A request sends the reasoning of the turns that opened the same way, and only the answer of the others (`without_bound_reasoning()` in `provider/request.rs`). Nothing is deleted: that reasoning is sent again once the chat goes back to how it was.
  - **What changes the opening:** going from typing to a voice call or back, a `#` command that follows the thread, switching search on or off, retrying without search, a question with an image when the connection can't search with images, and trimming the oldest turns.
  - **Where:** every Claude model, on Anthropic connections and through OpenRouter. The reasoning of other models always goes back.
  - **Through OpenRouter:** whether the error comes back [depends on the provider that serves the model](https://openrouter.ai/docs/cookbook/evaluate-and-optimize/model-migrations/claude-5-5). In a real test with Claude Opus 5.6 served by Claude Platform on AWS (23 December 2026), the reasoning that no longer matched was dropped on the way and no error came back. Velt leaves it out there too, so that it doesn't depend on the provider. In that test, none of the reasoning sent under this rule was dropped.
  - **Cost:** without that reasoning Claude may think again about what it had already worked out, and spend more tokens.
  - **Rule for new features:** `Opening` works because the turns after the first one are always sent the same. Anything that rewrites or skips one of them must also leave out Claude's reasoning after it.
- **Trimming (`history_for`):** Each question carries the earlier turns that fit in the replay budgets, newest first; when some are left out, the chat says so (`context_trimmed`). `REPLAY_SENT_BYTES` holds a question with four files at their limit, so the next question still has the files it is about.
- **Route lock (`Profile::same_route`):** Follow-ups and retries require the same profile route (provider, base URL, dialect, model, workspace/header binding). Changing routes keeps the old transcript readable and prompts a fresh chat.
- **Voice lifecycle broadcast:** `runner.rs` publishes `TurnLifecycle` events (`Started`, `Delta`, `ToolStarted`, `AnswerReset`, `Complete`, `Stopped`, `Failed`) over a `broadcast::channel(2048)` consumed by the Voice Call orchestrator.

---

## 3. Built-In Tools & Web Search Connectors

Tools are dispatched only when the **intersection** of profile capabilities, per-profile tool settings (Settings → Tools), available credentials, and turn resources allows them:

### End call

A spoken turn can offer `end_call` when the connection supports functions and any attached image also supports functions. Search settings are independent. A validated call accepts one `message` of up to 180 characters. The runner finishes the turn without another inference and retains only assistant text in history. A matching `TurnLifecycle::Complete` carries `end_call` to the active call. A lagged receiver can recover the same flag from the Rust turn snapshot. See [voice handling](voice-and-audio.md).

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

- **Limits:** `MAX_ATTACHMENTS = 4`, `MAX_IMPORT_BYTES = 16 MiB` per file, `MAX_TURN_BYTES = 6 MiB` combined per turn, `MAX_TEXT_BYTES = 96 KiB` per text file or paste, `MAX_PIXELS = 12,000,000` (12 MP), `MAX_EDGE = 4096 px`.
- **Pasted text vs. text files:** `compose()` (`session/plan.rs`) joins pasted text to the question, or to the argument of a `#` command, so a command works on it. When nothing was typed, the chat shows its first 280 characters as the question. A text *file* goes after the question under its name (`Input::context_text()`). Both are sent whole, and again with every later question that carries that turn.
- **Long texts in Anthropic's prompt cache:** When a message carries 16 KiB of text or more (question, paste, files and skill together), `mark_long_texts()` (`provider/request.rs`) adds `cache_control: {"type": "ephemeral"}` to it. Anthropic then keeps the request up to that text for five minutes, counted from the start of the last request that used it.
  - **Cost:** that part costs 25% more the first time, and 10% of the usual price or less, depending on the model, each time it is read. After five minutes without use it is written, and paid, as the first time.
  - **Which ones:** the last three. Anthropic takes four marks in a request and adds one of its own after a hosted search.
  - **Where there is none:** `#` commands, which bring their own instructions, and the synthesis pass, which turns the tools off. Instructions, tools and `tool_choice` are part of what has to match, so nothing else in the chat could read what those requests left.
  - **What makes it start again:** switching search on or off, adding the first image of the chat, going from typing to a voice call or back, and trimming the oldest turns.
- **Text that doesn't fit in the model:** Velt doesn't know the context size of a model, so it finds out from the refusal. One that arrives inside the stream names the cause (`context_length_exceeded`, read by `reported_error()` in `provider/stream.rs`). Otherwise the status is a general 400, 413 or 422, or a slow local server times out: if the request carries 16 KiB of text or more, `explain_length()` (`session/runner.rs`) says that the length may be the cause (`error.context_size`, `error.context_time`).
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
