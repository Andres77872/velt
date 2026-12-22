# Voice Call Optimization & Voice+Text Integration Plan

> [!IMPORTANT]
> **Status: Active unimplemented blueprint (Phases 0–4 NOT YET IMPLEMENTED).**
> Every latency bottleneck and Voice+Text integration finding (`F-01`–`F-29`) below was verified against the codebase and remains open in `HEAD`, with one partial platform exception: Windows WASAPI (`src-tauri/src/audio_io/windows.rs`) already uses `Condvar`-based `WakeSignal` wakeups and shares `RenderTapGate`.

This consolidated plan guides Velt's Live Voice Call Bot from its shipped baseline (~1,200–1,860 ms voice-to-voice TTFA on fast LLMs; 2,400–6,200+ ms on reasoning LLMs) down to **~550–850 ms (Phases 1–2)** and **~200–400 ms (Phases 3–4)** while unifying Voice Calls with text input, Skills, attachments, retries, citations, and barge-in memory.

---

## 1. Verified Baseline Findings (`F-01`–`F-29`)

Measured live benchmark anchor against production Fish Audio on PipeWire:
- `wss://api.fish.audio/v1/tts/live` (`s3-pro`): **Connect = 330 ms**, TTFA = 275 ms.
- `wss://api.fish.audio/v1/tts/live` (`drama-3`): **Connect = 332 ms**, TTFA = 242 ms.
- `POST /v1/tts` (`s3-pro`, `latency: low`, warm HTTPS pool): **TTFA = 135 ms**.

```mermaid
sequenceDiagram
    participant U as "User Speech"
    participant DSP as "DSP Thread (dsp.rs)"
    participant ASR as "Fish ASR WS (asr.rs)"
    participant ORC as "Orchestrator (orchestrator.rs)"
    participant RUN as "Assistant + Vault (runner.rs / vault.rs)"
    participant LLM as "LLM Provider (http.rs / provider)"
    participant TTS as "Fish TTS WS (tts.rs)"
    participant SPK as "Speaker (speaker.rs / audio_io)"

    U->>DSP: "16 ms PCM capture (sonora AEC3 + earshot VAD)"
    Note over DSP: "1) Batches 16 ms -> 40 ms (1280 B): 32/48 ms jitter"
    DSP->>ASR: "Binary MessagePack PCM (Nagle ON: +10-40 ms)"
    ASR-->>ORC: "EagerEndOfTurn (IGNORED — only sets asr_turn_open)"
    Note over ASR,ORC: "2) 200-400 ms idle wait for Committed"
    ASR-->>ORC: "Committed { text }"
    ORC->>RUN: "assistant.ask(Ask { skill: None, references: [], voice_mode: true })"
    Note over RUN: "3) Per-turn OS Vault lookup holding Config.stored Mutex (+20-120 ms)"
    RUN->>LLM: "HTTPS POST (full history + old base64 images, no prompt cache, reasoning ON)"
    Note over LLM: "4) 300-5,000+ ms TTFT (especially on reasoning/flagship models)"
    LLM-->>ORC: "TurnLifecycle::Delta"
    Note over ORC: "5) StreamSpeechFilter waits for .!?;: + trailing space (up to 120 chars: +150-400 ms)"
    ORC->>TTS: "6) NEW TCP + cold Rustls TLS 1.3 + WS Upgrade + start (+330 ms measured!)"
    ORC->>TTS: "7) Separate send(text) + send(flush) (2 writes, Nagle ON)"
    TTS-->>SPK: "24 kHz PCM16 -> Speaker (Linux pa_simple_drain / macOS 4 ms poll)"
```

### 1.1 Transport, Vault & Connection Findings (`F-01`–`F-08`)

| ID | Source Location | Verified Finding | Latency / UX Impact |
| --- | --- | --- | --- |
| **F-01** | `call/orchestrator.rs` (`L248-260`, `L524-536`), `call/tts.rs` (`L75-107`) | **Per-turn cold TTS WebSocket:** `spawn_live_tts_task` opens a fresh WS after `StreamSpeechFilter` emits chunk 1, then closes it on finish, barge-in, or `AnswerReset`. | **+330 ms** measured connect penalty on every turn and after every tool call. |
| **F-02** | `fish/asr_ws.rs` (`L192`), `fish/tts_ws.rs` (`L99`) | **Cold `rustls::ClientConfig` + Nagle ON:** `connect_async` defaults to `disable_nagle = false` and builds a fresh TLS config (empty PSK session cache) every call. | **+10–40 ms** Nagle stalls + **+40–120 ms** lost TLS 1.3 resumption. |
| **F-03** | `call/tts.rs` (`L157-173`) | **Un-coalesced `text` + `flush` writes:** Two separate `sink.send().await` calls per flushed chunk. | Extra TLS record / packet overhead per chunk. |
| **F-04** | `call/asr.rs` (`L140-258`) | **Mode switch tears down ASR WS:** Toggling `HandsFree ↔ PushToTalk` closes and reopens WS (640 ms / 16-frame buffer cap). | **+150–350 ms** hitch; speech clip risk. |
| **F-05** | `call/asr.rs` (`L333-371`) | **Zero transient ASR auto-reconnect:** Any `WsMsg::Close` or transient I/O error emits `AsrBridgeEvent::Fatal` and kills the call. | Brief Wi-Fi blips hang up calls abruptly. |
| **F-06** | `call/mod.rs` (`L101-157`) | **Strictly serial call startup:** Runs `load_fish_key` → `connect_asr_realtime` → `spawn_blocking(CaptureStream + SpeakerHandle)` sequentially. | **+150–400 ms** slower `Connecting → Listening`. |
| **F-07** | `velt-core/src/http.rs` (`L8-15`), `audio/mod.rs` (`L46-52`) | **Untuned `reqwest::Client` pools:** Omit `tcp_nodelay(true)`, `pool_idle_timeout`, and `http2_keep_alive_interval` / `http2_keep_alive_while_idle`. | NATs/CDNs drop idle HTTPS pools during conversational pauses. |
| **F-08** | `session/runner.rs` (`L31`, `L278`), `config/credentials.rs` (`L125-139`), `vault.rs` (Linux/macOS/Windows `win_cred::get` `L229-244`) | **Per-turn OS Vault IPC under `Config.stored` Mutex:** Locks `Config.stored` across `vault.get()` on every turn and search call (Linux D-Bus DH thread, macOS Keychain IPC, Windows `CredReadW`). | **+20–120+ ms** per turn + stalls `audio_settings()` / `language()` reads on the same mutex. |

### 1.2 LLM, Pipeline & DSP Findings (`F-09`–`F-21`)

| ID | Source Location | Verified Finding | Latency / UX Impact |
| --- | --- | --- | --- |
| **F-09** | `provider/request.rs` (`L75-157`) | **No call-mode reasoning suppression:** `voice_mode == true` adds no `reasoning.effort` (OpenAI), `output_config.effort` (Anthropic), `provider.sort: "latency"` (OpenRouter), or lower `max_tokens`. | Reasoning models spend **1,000–5,000+ ms** thinking silently before word 1. |
| **F-10** | `provider/request.rs` (`L86-101`) | **Almost no prompt caching:** Anthropic gets `cache_control: ephemeral` only on messages with 16 KiB of text or more (`mark_long_texts()`), and a plain-string `system` without one; OpenAI omits `prompt_cache_key`. | Multi-turn calls re-prefill full system/skill/history prefix (**+150–600 ms** TTFT). |
| **F-11** | `session/runner.rs` (`L79-83`), `provider/types.rs` (`L158-176`) | **Unbounded multi-turn image & evidence replay:** Re-sends up to 10 MiB of historical base64 images and 192 KiB of raw evidence on every follow-up spoken turn. | **+300–1,000+ ms** vision prefill penalty on every turn after a screenshot. |
| **F-12** | `audio/settings.rs` (`L93-117`), `session/plan.rs` (`L36-42`) | **No dedicated Call Mode profile override (`call_profile_id`):** Heavyweight chat users cannot auto-route calls to a fast model without hitting `error.turn_route`. | Forces manual trade-off between chat depth and call speed. |
| **F-13** | `fish/asr_ws.rs` (`L73-74`), `call/orchestrator.rs` (`L379-391`) | **`EagerEndOfTurn` decoded but unused:** Orchestrator only sets `asr_turn_open = true` and waits idly for `Committed`. | Wastes **200–400 ms** of lead time per hands-free utterance. |
| **F-14** | `audio/filter.rs` (`L189-199`, `L342-382`), `fish/mod.rs` (`L67-81`) | **Conservative first-chunk wait & missing `chunk_length`:** Requires `min_chars = 20` + `.!?;:\n` + trailing ASCII space (or 120-char comma/space fallback with `flush = false`); omits `chunk_length`. | **+150–400 ms** wait on clause-heavy openings before chunk 1. |
| **F-15** | `call/orchestrator.rs` (`L548-581`) | **Abrupt `AnswerReset` preamble chop + silent tool gap:** Cancels preamble TTS immediately on `AnswerReset`, leaving 1.5–4 s dead air during `ToolRunning`. | Jarring mid-word audio cutoff and dead silence. |
| **F-16** | `fish/asr_ws.rs` (`L103-128`) | **`stt_language` & `context.terms` omitted from Realtime ASR:** `encode_asr_config` ignores `AudioSettings.stt_language` and supplies no domain/attachment terms. | Lower accuracy on technical terms and pinned languages. |
| **F-17** | `call/dsp.rs` (`L451-463`) | **Misaligned 40 ms ASR batching:** Capture is 16 ms (`256`), APM is 10 ms (`160`), yet send buffer batches `1280 B` (40 ms) causing 32/48 ms jitter. | **+16–28 ms** packetization latency + jitter. |
| **F-18** | `call/dsp.rs` (`L38`, `L406-415`) | **Fixed 224 ms PTT post-roll:** Always drains 14 frames after PTT release even if speech already ended. | **+100–160 ms** avoidable lag on every PTT turn. |
| **F-19** | `call/dsp.rs` (`L376-392`) | **Brittle consecutive-frame barge-in:** Requires 16 consecutive frames (`256 ms`) `>= 0.72`; any single 16 ms dip resets counter to `0`. | Missed or sluggish interruptions on natural speech. |
| **F-20** | `call/dsp.rs` (`L310`), `call/tts.rs` (`L252`) | **Hot-path heap allocations:** `apm_in_queue.drain(..APM_FRAME).collect()` allocates 100×/s on DSP thread; `tts_sink.push(pcm.clone())` copies every PCM chunk. | Allocator jitter on audio threads. |
| **F-21** | `audio/speaker.rs` (`L222-225`), `audio_io/linux.rs`, `audio_io/macos.rs` (`L189`, `L369`) | **Platform audio tail & polling:** `speaker.rs` refreshes latency only every 500 ms; Linux `pa_simple_drain()` adds 50–150 ms tail & 120 ms render-tap backlog; macOS polls with `sleep(4ms)`. *(Windows `windows.rs` already uses `Condvar` `WakeSignal`.)* | Slower `Speaking → Listening` turnaround and looser Linux AEC3 delay tracking. |

### 1.3 In-Call Voice + Text Integration Findings (`F-22`–`F-29`)

| ID | Source Location | Verified Finding | UX Impact |
| --- | --- | --- | --- |
| **F-22** | `ui/features/composer.ts` (`L143-166`), `call/orchestrator.rs` (`L472-479`) | **Staged Skill chip silently dropped:** Voice Dock shows `chosenSkill`, but `orchestrator.rs` hardcodes `skill: None, references: vec![]`. | User sees active Skill chip, speaks, and Skill is ignored. |
| **F-23** | `ui/features/feed.ts` (`L190`), `call/{mod,orchestrator,tts}.rs`, `audio/state.rs` | **`VoiceSnapshot.turn_id` never set in calls:** `feed.ts` `.speaking-slot` equalizer requires `voice.turn_id === turnId` which stays `None`. | Built-in per-turn speaking equalizer never activates. |
| **F-24** | `call/orchestrator.rs` (`L511-634`) | **Orchestrator ignores `TurnLifecycle::Started`:** Clicking `Retry` or submitting text during a call runs silently with no TTS, no dock state, and no echo suppression. | Retried voice turns are mute. |
| **F-25** | `ui/features/voice/chrome.ts` (`L101`), `ui/shell/template.ts` (`L69-89`), `composer.ts` (`L157`) | **Composer & multimodal tools hidden in call:** Hiding `#composer` blocks typing, `@` paste menu, Skills picker, Web Search toggle, and clipboard screenshot offer chip. | Cannot type exact URLs/code, toggle search, or pick skills mid-call. |
| **F-26** | `ui/features/feed.ts` (`L347`), `audio/read_aloud.rs` (`L25-27`) | **Past-turn `Listen` hits `error.voice_busy`:** Buttons stay clickable during calls and return a busy error instead of routing through the call's speaker/TTS. | Broken replay UX mid-call. |
| **F-27** | `attachments.ts` (`L89`), `popovers.ts` (`L210`), `shortcuts.ts` (`L106,112,124,129`), `chrome.ts` (`L229-239`) | **Focus loss & flickering captions:** Attachment actions focus hidden `#question`; interim captions overwrite `#voice-dock-hint` and vanish on `renderVoiceChrome()`. | Broken keyboard focus and flickering captions mid-call. |
| **F-28** | `session/mod.rs` (`L126-146`), `session/runner.rs` (`L443-486`) | **Barge-in history drift:** Stopping mid-stream omits the turn from `state.history` entirely; interrupting during TTS playback leaves the full unspoken answer in `state.history`. | LLM forgets what it spoke or assumes user heard unspoken paragraphs. |
| **F-29** | `audio/mod.rs` (`L34`), `call/mod.rs` (`L239-240`) | **Citation conflict & frozen settings:** `VOICE_CALL_PROMPT` forbids `[S1]` even though `filter.rs` strips `[S1]` before TTS; `barge_in` & `echo_cancellation` do not hot-reload mid-call. | Missing clickable `[S1]` citations on web-searched voice turns. |

---

## 2. Target Architecture Designs

### 2.1 Persistent `TtsTransport` & Resilient `AsrTransport`

```mermaid
stateDiagram-v2
    [*] --> Cold
    Cold --> Warming: "Call start / SpeechStart / EagerEndOfTurn / Prewarm"
    Warming --> WarmIdle: "WS connected (Shared Rustls + TCP_NODELAY)"
    Warming --> Cold: "Connect failed (error on active turn only)"
    WarmIdle --> Streaming: "BeginTurn(settings, epoch) -> feed(start)"
    WarmIdle --> Cold: "Server idle close / Ping error / tts_model changed / Idle TTL"
    Streaming --> WarmIdle: "Clean finish -> reset carry & alignment"
    Streaming --> Aborting: "CancelTurn (Barge-In / AnswerReset / Speaker fail)"
    Aborting --> Warming: "Async stop+close old WS (<= 1 closing); pre-warm fresh WS"
```

- **Persistent `TtsTransport` (`src-tauri/src/audio/call/tts.rs`):**
  - Keep one warm `/v1/tts/live` WS across turns (`finish` → reset PCM odd-byte `carry` → fresh `start` on the same socket, **0 ms connect**).
  - Never reuse an interrupted/aborted socket (`VC-02`); detach into a single bounded async teardown (150 ms timeout) while pre-warming the replacement (keeping peak Fish connections **≤ 3**, well below Starter's 5-connection ceiling, `VC-03`).
  - Poll `ws.next()` continuously in `WarmIdle` + 15 s `WsMsg::Ping`; transparently retry **once** on a fresh socket if a `WarmIdle` write fails before audio arrives (`VC-01`).
  - Coalesce `sink.feed(start)` + `sink.feed(text)` + `sink.feed(flush)` + `sink.flush()` into one write; replace `pcm.clone()` with `std::mem::take(&mut pcm)`.
  - Only cycle the `WarmIdle` socket when `tts_model` changes; `voice_id`/`speed`/`latency`/sampling updates ride cleanly on the next turn's `start` frame.
- **Upgraded `AsrTransport` (`call/asr.rs`, `fish/asr_ws.rs`):**
  - Send MessagePack named-map `configure` (`turn_detection`, `results`, `language`, `context.terms`) for zero-reconnect `HandsFree ↔ PushToTalk` switching and live vocabulary biasing, with automatic fallback to epoch-tagged reconnect on server rejection (`VC-04`).
  - Replace fatal drops with bounded jittered auto-reconnect (`200 ms → 600 ms → 1,500 ms`, 48-frame / ~1.5 s buffer, non-fatal `VoicePhase::Reconnecting`) while keeping `CaptureStream` + `SpeakerHandle` open.
- **Shared `Connector::Rustls` + `TCP_NODELAY` (`fish/mod.rs`):** Process-wide `OnceLock<Arc<rustls::ClientConfig>>` with `webpki-roots`, TLS 1.3 1-RTT PSK resumption (`enable_early_data = false`, `VC-07`), and `disable_nagle = true`.
- **Zeroizing Credential Cache & HTTP/2 Pool Tuning (`config/{store,credentials}.rs`, `http.rs`):**
  - Drop `Config.stored` Mutex before `vault.get()`; cache resolved `Secret`s (`Zeroizing<String>`) keyed strictly by unique `Uuid` vault reference (evicted on every save/remove, `VC-08`).
  - Tune `reqwest::Client` pools with `tcp_nodelay(true)`, `pool_idle_timeout(90s)`, `http2_keep_alive_interval(20s)`, `http2_keep_alive_while_idle(true)`.
- **Parallel Call Startup (`call/mod.rs`):** Run `load_fish_key → (connect_asr + prewarm_tts)` concurrently with `spawn_blocking(CaptureStream → SpeakerHandle)` (preserving BT HFP order and atomic cancel-cleanup gate, `VC-09`).

### 2.2 Call-Mode LLM TTFT, `EagerEndOfTurn` Speculation, Streaming Filter & DSP

> **Invariant:** All LLM parameter overrides and history slimming apply **strictly when `voice_mode == true`**; standard text chat remains byte-identical.

- **Provider call-mode speed overrides (`provider/request.rs`):**
  - **OpenAI (`Responses`):** `reasoning: { effort: "none" }` (with session-cached HTTP 400 downgrade `none → low → omit`, `VC-06`), `max_output_tokens: 1024`, `prompt_cache_key: <session-uuid>`.
  - **Anthropic (`Messages`):** `output_config: { effort: "low" }` (400 fallback), `max_tokens: 1024`, and 3 `cache_control: { type: "ephemeral" }` breakpoints (system block, final tool definition, previous assistant message). Anthropic rejects a request with more than four, and `mark_long_texts()` already sets up to three, so both must share that limit.
  - **OpenRouter:** `provider: { sort: "latency" }`, `max_tokens: 1024`.
  - **Compatible:** Optional `max_tokens: 1024` only (no vendor-specific keys).
- **Dedicated `call_profile_id: Option<String>` + call-mode history slimming:** Let users route Voice Calls to a fast connection (using plain-text cross-dialect replay projection when dialects differ, `VC-12`), and project old base64 images (`>= 2` image turns back) and stale raw search JSON to compact text stubs without mutating stored `Replay`. A stub changes an earlier message, so Claude's reasoning after it has to be left out too (`without_bound_reasoning()`), or its newer models refuse the request.
- **Two-tier `EagerEndOfTurn` speculation (`orchestrator.rs`, opt-in `speculative_replies`):**
  - *Tier 1:* Ensure `TtsTransport` is `WarmIdle` on `SpeechStart`/`EagerEndOfTurn`.
  - *Tier 2:* Start a buffered speculative LLM stream with **zero UI mutation, zero audio output, and deferred tool execution** (omitting `HostedSearch`, `VC-05`); promote immediately on normalized `Committed` match or cancel silently on `TurnResumed`.
- **Adaptive `StreamSpeechFilter` (`filter.rs`) & Tool-Call Bridging:**
  - Chunk 1: emit at `.!?` after `>= 6` chars (guarding decimals `3.14`/`v1.2` and abbreviations `Dr.`/`e.g.`, `VC-14`), soft clause `,;:—` after `>= 18` chars / 4 words, or whitespace at `>= 65` chars (+ 45 ms idle-delta timer). Chunks 2..N: full sentences (`>= 48` chars, `flush = true` only on sentence end / EOF).
  - Allow `[S1]` visual citations in `VOICE_CALL_PROMPT` (stripped before TTS); summarize Markdown tables (`"Table shown in chat."`) and bare URLs (hostname only).
  - On `ToolStarted`, finish draining any spoken preamble instead of chopping it mid-word on `AnswerReset`, and play an inline subtle searching earcon via `SpeakerHandle` if silent tool wait exceeds 500 ms.
- **DSP & OS Audio Tuning:** Align ASR send framing to `32 ms` (`1024 B`) or `20 ms` (`640 B`); eliminate per-10 ms `Vec` allocation in `dsp.rs`; refresh `playback_latency_ms` on first write + every 100 ms; VAD-short-circuited PTT post-roll (`64 ms` silence / `176 ms` cap); leaky-counter barge-in (`80 ms` duck / `192 ms` interrupt); Phase 4 Linux async `libpulse.so.0` streams (`VC-15`) and macOS `Condvar` wakeup (matching Windows `WakeSignal`).

### 2.3 Target End-to-End Latency Budget

| Stage | Current (Fast LLM) | Current (Reasoning LLM) | After Phases 1–2 | After Phases 3–4 |
| --- | --- | --- | --- | --- |
| DSP framing + ASR WS | ~60–90 ms | ~60–90 ms | ~25–35 ms | ~20–30 ms |
| Eager EOT → Committed wait | ~250–350 ms | ~250–350 ms | ~250–350 ms | **~0 ms** *(overlapped)* |
| Vault + LLM TTFT | ~300–550 ms | **1,500–5,000+ ms** | ~150–260 ms | ~60–140 ms *(net)* |
| First-chunk filter wait | ~150–400 ms | ~150–400 ms | ~50–100 ms | ~50–90 ms |
| TTS WS connect + `start` | **~330 ms** *(measured)* | **~330 ms** *(measured)* | **~0 ms** *(warm)* | **~0 ms** |
| Fish `s3-pro` TTFA + Speaker | ~100–140 ms | ~100–140 ms | ~75–100 ms | ~60–90 ms |
| **Total Voice-to-Voice TTFA** | **~1,190–1,860 ms** | **~2,390–6,260+ ms** | **~550–845 ms** | **~190–350 ms** |

### 2.4 Hybrid Call Dock & Barge-In History Reconciliation

- **Core bug fixes (Phase 1):** Promote `staged_skill` (`name`, `references`, `pinned_for_call`) into Rust `Assistant` state; adopt `TurnLifecycle::Started` in `orchestrator.rs`; populate & clear `VoiceSnapshot.turn_id`; add `focusActiveInput()`, stable `appState.liveCaption`, and clipboard image offer chip in `#voice-dock-attachments`; hot-reload `barge_in` (`Arc<AtomicBool>`), `stt_language`, and `tts_model` mid-call.
- **Hybrid Call Dock (`#voice-dock`, Phase 2):** Keep `#voice-text-row` hidden by default; expose `Attach ▾`, `Skills`, `Search`, and `⌨ Type` (`Cmd/Ctrl+K`) in the dock. Submitting text sends `Ask { voice_mode: true }` (with inline `🔊/🔇` toggle); `Escape` collapses `#voice-text-row` without ending the call; `typing_hold: AtomicBool` pauses hands-free VAD while typing (`VC-10`, `VC-11`). Route past-turn `Listen` clicks through `CallReplayTurn` on the active call's `TtsTransport` + `SpeakerHandle`.
- **Barge-in spoken-prefix reconciliation (Phase 3):** Track `played_samples: AtomicU64` in `SpeakerHandle` paired with `/v1/tts/live/with-timestamp` (or chunk-sample proportional fallback) to compute `heard_ms = (played_samples / 24) - playback_latency_ms` (`VC-13`), calling `Assistant::reconcile_interrupted_turn(turn_id, heard_prefix)` so `Replay` stores `"{heard_prefix}… [interrupted by user]"` while `#feed` retains the full readable reply.

---

## 3. Risk Register (`VC-01`–`VC-16`)

| ID | Risk | Severity | Required Mitigation |
| --- | --- | :---: | --- |
| `VC-01` | Silent server close of `WarmIdle` TTS WS | High | Poll `ws.next()` + 15 s `Ping` in `WarmIdle`; transparent one-shot retry on fresh socket if write fails pre-audio. |
| `VC-02` | Stale audio bleed from interrupted TTS WS | Critical | Never reuse aborted sockets; async teardown + fresh standby; retain monotonic `SpeakerHandle.epoch`. |
| `VC-03` | Rapid barge-ins exceeding Fish Starter 5-conn limit | High | Cap at ≤ 1 active/warming + ≤ 1 closing TTS socket (peak ≤ 3 total including ASR). |
| `VC-04` | Fish ASR rejects in-place `configure` mode switch | High | MessagePack named map + Phase 0 smoke test + automatic fallback to epoch-tagged reconnect. |
| `VC-05` | Speculative `EagerEndOfTurn` bills tools / leaks UI | Critical | Local delta buffer only; hold client tools until `Committed`; omit `HostedSearch` from speculation; max 1 in-flight. |
| `VC-06` | Provider HTTP 400 on locked reasoning/thinking models | Critical | Session-cached `(provider, base_url, model)` 400 downgrade (`none → low → omit`) + retry. |
| `VC-07` | TLS 1.3 0-RTT early-data replay risk | Medium | Keep `enable_early_data = false`; use 1-RTT PSK resumption via shared `Arc<rustls::ClientConfig>`. |
| `VC-08` | Credential cache serves stale/revoked API key | Critical | Key cache strictly by unique `Uuid` vault ref; store `Zeroizing<String>`; evict on save/remove/shutdown. |
| `VC-09` | Parallel call startup hot-mic leak (`ISS-16`) | Critical | Check `has_fish_audio_key()` first; keep atomic commit gate + synchronous `CaptureStream` drop on fail/cancel. |
| `VC-10` | Hands-Free VAD hijacks turn while typing in dock | High | `typing_hold: AtomicBool` suppresses hands-free commit while `#voice-text-row` has active typing. |
| `VC-11` | `Space` PTT intercepts typing inside dock input | High | Retain `isCallSpacePttTarget` blocking `input, textarea, select, [contenteditable]` + release PTT on input focus. |
| `VC-12` | Dedicated `call_profile_id` trips `error.turn_route` | High | Project cross-dialect history via `provider::assistant_text` plain-text replay for `call_profile_id`. |
| `VC-13` | Barge-in truncation cuts too early/late | Medium | Conservative `played_ms - playback_latency_ms`, snap to word boundary, drop fragments `< 250 ms`. |
| `VC-14` | Clause-first filter splits `3.14` / `v1.2` / `Dr.` | Medium | Guard digit-dot-digit, comma-in-digits, and common abbreviations in `find_flush_boundary`. |
| `VC-15` | Linux async `libpulse` callback panic/deadlock | High | Lock-free SPSC `ringbuf` + atomics only inside callbacks, zero `.unwrap()`, retain `pa_simple` fallback. |
| `VC-16` | Hybrid Call Dock overflows `420px` ES / 200% zoom or breaks CSP | Medium | Collapse secondary labels to icons `< 460 px`, collapsible `#voice-text-row`, zero inline `style=` check. |

---

## 4. Phased Implementation Roadmap & Validation Playbook

1. **Phase 0 — Live Protocol Smoke Checks & Timing Baseline (`VELT_VOICE_TIMING=1`):**
   - Run `#[ignore]` Fish live tests in `crates/velt-core/tests/audio.rs` validating: (a) TTS WS `finish → start` multi-turn reuse, idle TTL (`5/30/60 s`), `/v1/tts/live/with-timestamp`, and `chunk_length: 100`; (b) ASR WS in-place MessagePack `configure` (`auto ↔ manual` + `context.terms`); (c) shared `rustls::ClientConfig` resumption delta.
   - Add `VELT_VOICE_TIMING=1` stderr waterfall logging (`speech_end→eager_eot→committed→key_ready→llm_first_delta→first_chunk→tts_ready→first_pcm→speaker_write`).
2. **Phase 1 — Quick Latency Wins & 5 Integration Bug Fixes (~400–1,500+ ms saved):**
   - Shared `rustls` + `disable_nagle = true`, coalesced TTS `feed`/`flush`, zero-copy `std::mem::take(&mut pcm)`.
   - UUID-keyed zeroizing credential cache + mutex drop before `vault.get()`.
   - `reqwest` HTTP/2 keepalive tuning + call-mode LLM fast defaults (with `VC-06` 400 fallback).
   - Parallel call startup, 32 ms (`1024 B`) ASR framing, zero-alloc `dsp.rs`, 100 ms speaker latency refresh.
   - Fix `F-22` (`staged_skill`), `F-23` (`snap.turn_id`), `F-24` (`TurnLifecycle::Started`), `F-27` (`focusActiveInput` + `liveCaption`), and clipboard offer chip in dock.
3. **Phase 2 — Persistent WS Transports, Adaptive Filter & Hybrid Call Dock:**
   - Persistent `TtsTransport` actor + in-call `Listen` (`CallReplayTurn`).
   - Resilient `AsrTransport` (in-place `configure` + backoff auto-reconnect + `VoicePhase::Reconnecting`) + mid-call settings hot-reload.
   - Clause-first `StreamSpeechFilter` (`VC-14`), `[S1]` citations in `VOICE_CALL_PROMPT`, table/URL speech summaries, and tool-call preamble bridging + inline searching earcon.
   - Hybrid Call Dock (`Attach ▾`, `Skills`, `Search`, `#voice-text-row`, `typing_hold`) with `420 px` ES / 200% zoom & EN/ES parity.
4. **Phase 3 — Sub-400 ms Speculation, Barge-In Memory & Fast Call Profile:**
   - 2-tier `EagerEndOfTurn` speculation (`VC-05`), `/v1/tts/live/with-timestamp` + `played_samples` barge-in history reconciliation, `call_profile_id` + call-mode history slimming (`VC-12`), VAD-short-circuited PTT post-roll & leaky-counter barge-in.
5. **Phase 4 — Platform Audio Frontier & OpenAI Responses WS:**
   - Linux async `libpulse.so.0` streams (`VC-15`), macOS `Condvar` wakeup (matching Windows `WakeSignal`), and persistent `wss://api.openai.com/v1/responses` transport (`generate: false` warm-up + `previous_response_id` deltas, ZDR-safe, HTTPS SSE fallback).

### Acceptance Targets (Linux PipeWire, macOS CoreAudio & Windows WASAPI)
- **Headless CI tests:** Mock WS reuse (`conn_count == 1`), stale-socket retry, barge-in peak sockets ≤ 3, ASR `configure` + reconnect, Vault single-read cache & invalidation, `voice_mode == false` payload byte-identity, `VC-06` 400 downgrade, `TurnLifecycle::Started` adoption, speculative promotion/cancel, barge-in reconciliation, and `VC-14` filter edge cases.
- **Hardware latency targets:** Turn 2+ `first_chunk→tts_ready <= 2 ms` (`tts_reused=true`); Phase 2 median `Committed → SpeakerWrite <= 750 ms`; Phase 3 speculative hit `<= 400 ms`; 30-minute soak & Bluetooth HFP switch with flat RSS and zero leaks.
