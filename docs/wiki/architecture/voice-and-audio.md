# Voice & Audio Architecture

Velt provides opt-in Voice Mode powered by **Fish Audio** and a pure-Rust native audio/DSP pipeline (zero WebView `getUserMedia`, zero GStreamer bundling, zero C `libopus` dependency). All three user-facing modes — **Composer Dictation**, **Read-Aloud**, and **Live Voice Call** — are shipped across Linux, macOS, and Windows.

> [!NOTE]
> This page documents the **shipped Voice Mode baseline**. The active Phases 0–4 plan to slash Voice Call turnaround latency (persistent TTS WS, credential caching, call-mode LLM tuning, Hybrid Call Dock, barge-in history reconciliation) is tracked in [Voice Call Optimization & Voice+Text Integration](../roadmap/voice-call-optimization.md).

---

## 1. Crate Split & Module Layout

| Layer | Modules | Responsibility |
| --- | --- | --- |
| **Headless Core** (`crates/velt-core/src/audio/`) | `mod.rs`, `settings.rs`, `types.rs`, `wav.rs`, `filter.rs`, `fish/{mod,rest,asr_ws,tts_ws}.rs` | `AudioSettings` schema, `VoiceMode`/`VoicePhase`/`VoiceSnapshot` DTOs, 44-byte RIFF PCM16 WAV encoder, `StreamSpeechFilter` & `prepare_read_aloud`, hard-pinned Fish Audio REST & WebSocket clients. |
| **Native Audio I/O** (`src-tauri/src/audio_io/`) | `mod.rs`, `linux.rs`, `macos.rs`, `windows.rs`, `render_tap.rs` | Per-OS `CaptureStream` (16 kHz mono `i16`), `PlaybackStream` (24 kHz mono `i16`), device enumeration, dynamic latency queries, and `RenderTapGate` causal playback tap for AEC3. |
| **Audio Runtime** (`src-tauri/src/audio/`) | `mod.rs`, `state.rs`, `speaker.rs`, `meter.rs`, `earcon.rs`, `mic_test.rs`, `dictation.rs`, `read_aloud.rs`, `call/{mod,dsp,asr,tts,orchestrator}.rs` | Mutual-exclusion session state (`AudioState`), epoch-gated `SpeakerHandle`, 30 Hz binary level meter, synthesized dictation earcons, dictation/read-aloud/call pipelines. |
| **Frontend** (`ui/`) | `features/voice/{chrome,dictation,call,read_aloud}.ts`, `settings/tabs/voice.ts`, `lib/audio_viz.ts`, `styles/voice.css` | Composer dictation strip & inline PTT, per-turn Listen/Pause/Stop, compact Voice Call dock & header pill, `<canvas>` 2D visualizer, Settings → Voice tab. |

---

## 2. Verified Fish Audio Wire Protocol Reference

All Fish Audio URLs are hard-pinned in [`crates/velt-core/src/audio/fish/mod.rs`](../../../crates/velt-core/src/audio/fish/mod.rs) and use `audio_http_client()` (`redirect::Policy::none()`, `connect_timeout(10s)`, `set_sensitive(true)` Bearer auth).

### Endpoints & Headers

> [!IMPORTANT]
> **Critical header rule (`ISS-01`):** Fish Audio selects both TTS and ASR models via the **`model: <id>` HTTP/WebSocket header**, not the JSON body. Omitting or misspelling the header silently downgrades TTS to `s2.1-pro` and Realtime ASR to `transcribe-stream-1`.

| Endpoint | Transport | `model` Header | Velt Usage & Limits |
| --- | --- | --- | --- |
| `GET https://api.fish.audio/apikey/self` | HTTPS JSON | *(none)* | `test_key()` — validates both Classic and Scoped keys (12 s timeout, 64 KiB cap). |
| `POST https://api.fish.audio/v1/tts` | HTTPS chunked PCM16 | `s3-pro`, `drama-3`, `s3-pro-free` | Read-Aloud & Settings voice preview (20 s header / 30 s per-chunk timeout, 64 MiB stream cap, 32 KiB text cap, 24 kHz mono `i16` LE). |
| `wss://api.fish.audio/v1/tts/live` | WSS Binary (**MessagePack named maps**) | `s3-pro`, `drama-3`, `s3-pro-free` | Live Voice Call bidirectional TTS (`start` with `text: ""`, `text`, `flush`, `stop`; server `audio` / `finish` / `error`; 12 s connect, 45 s stream / 20 s finish read timeout). |
| `POST https://api.fish.audio/v1/asr` | HTTPS `multipart/form-data` | `transcribe-2-pro` | Composer dictation (`dictation.wav`, `ignore_timestamps="true"`, `diarize="false"`, `tag_audio_events="false"`, optional `language`; 60 s timeout, 512 KiB JSON cap, max 5 min / 9.6 MiB WAV). |
| `wss://api.fish.audio/v1/asr/realtime` | WSS Binary (**MessagePack named maps**) | `transcribe-stream-2` | Live Voice Call streaming STT (`config`, `audio` via `serde_bytes`, `finalize`, `audio_done`, `agent_speaking`, 15 s `keepalive`; server events: `session_started`, `configured`, `speech_start`, `user_turn_taken`, `draft`, `eager_end_of_turn`, `turn_resumed`, `committed`, `session_done`, `error`). |
| `GET https://api.fish.audio/model` | HTTPS JSON | *(none)* | Voice Catalog browser (`page_size=24`, `licensed=true` / `self=true` / community, `title` search; 15 s timeout, 2 MiB JSON cap). |

### Verified Wire Quirks & Model Matrix

| Model | Role & Characteristics | Pricing (Dec 2026) | Velt Handling |
| --- | --- | --- | --- |
| **`s3-pro`** *(default)* | Ultra-low-latency conversational engine (~40–100 ms TTFA), 68 languages (11 native-tier incl. EN/ES), built-in context-aware normalization (`normalize: true`). | \$15 / 1M UTF-8 bytes | Default model. Ignores `temperature`/`top_p`/`repetition_penalty`, so Velt omits those fields and hides those sliders in Settings. Supports `latency: "balanced"` (default) and `"low"`. |
| **`drama-3`** | Expressive/directed 35B MoE voice acting model; supports plain-language `[direction]` cues. | \$50 / 1M UTF-8 bytes | Exposes `temperature` (`0.7`), `top_p` (`0.7`), and sends `repetition_penalty: 1.2`. Currently requests `24,000 Hz` PCM (matching Velt's playback pipeline). |
| **`s3-pro-free`** | Free prototyping tier. | \$0 | Does **not** support `latency: "low"` — Velt auto-clamps `low → balanced` and hides the latency control (`ISS-04`). |

- **MessagePack named maps mandatory on BOTH WebSockets (`ISS-02`):** Both `/v1/tts/live` AND `/v1/asr/realtime` require `rmp_serde::to_vec_named()` sent as `WsMsg::Binary` (positional arrays from `to_vec()` and JSON text frames are rejected with `4400`).
- **Default Voice Pinning (`FISH_DEFAULT_VOICE_ID`):** Omitting `reference_id` leaves Fish autoregressive models unconditioned, sampling a different random voice every session. When `AudioSettings.voice_id` is empty, `effective_voice_id()` pins **Sarah** (`933563129e564b19a115bedd57b7406a`). HTTP 400/404 `"Reference not found"` maps to `error.voice_not_found`; HTTP 402 maps to `error.http_credits`; HTTP 429 maps to `error.http_rate_delay`.
- **Bracket & tag collision hygiene (`ISS-03`, `ISS-05`):** Fish TTS interprets `[...]` as style/emotion cues, and Fish ASR can emit `<|speaker:0|>` or `[noise]` tags. Velt sends `diarize=false` + `tag_audio_events=false`, strips `<|...|>` in `clean_asr_text()`, and strips `[S\d+]` citations, Markdown syntax, and ordinary brackets (unless `expressive_cues` is enabled) in `crates/velt-core/src/audio/filter.rs`.
- **Starter concurrency ceiling:** Starter Fish accounts (< \$100 spend) allow 5 concurrent connections. Velt's `AudioState` enforces mutual exclusion across dictation, read-aloud, and calls so active voice traffic stays ≤ 2 steady-state connections.

---

## 3. The Three Shipped Voice Modes

### 3.1 Composer Dictation (`src-tauri/src/audio/dictation.rs`, `earcon.rs`)

- **Four `DictationMode`s:**
  - `toggle` *(default)*: Click/shortcut starts recording; click/shortcut/`Enter` finishes and transcribes.
  - `push_to_talk`: Hold button or shortcut (`>= 220 ms` min hold suppresses accidental taps); release finishes with a **280 ms post-roll buffer** (`PTT_POST_ROLL_MS`) so final syllables aren't clipped. Dragging `> 72 px` off the inline PTT target cancels (with `56 px` hysteresis).
  - `hybrid`: Tap `< 300 ms` latches into toggle mode; hold `>= 300 ms` behaves as push-to-talk.
  - `auto_stop`: Local `earshot` VAD + `AutoStopTracker` (160 ms earcon grace, 80 ms voice onset, configurable silence `1200`/`1800`/`2600 ms`, 560 ms `"Finishing…"` cue, 8 s no-speech auto-cancel).
- **Local DSP & UX:** Optional `sonora` APM (HPF + NS + AGC2 `AdaptiveDigital`), 24 kHz raised-cosine sine earcons (`Start` 520→680 Hz, `Stop` 600→440 Hz, `Cancel` 310→230 Hz), zero-PCM local guard (skips API call on dead/muted mic), `Right Ctrl + key` chord guard, `window.blur` safety release, and `execCommand("insertText")` so `Ctrl/Cmd+Z` natively undoes dictated text.
- **Dictation activation** — `disabled` (button only on first run) or one of six keyboard presets, `primary_shift_v` (legacy default), `primary_shift_space`, `ctrl_space`, `alt_space`, `right_ctrl`, `f8` — with automatic conflict detection against the global summon shortcut (`ui/lib/dom.ts::dictationShortcutConflict`).

### 3.2 Read-Aloud (`src-tauri/src/audio/read_aloud.rs`, `speaker.rs`)

- Triggered from **Listen** under any completed assistant reply or **Preview** in Settings → Voice.
- Runs `filter::prepare_read_aloud()` → `fish::tts_rest_stream()` (`POST /v1/tts`) → dedicated OS thread `"velt-speaker"` (`SpeakerHandle`) streaming 20 ms (`480`-sample) slices at 24 kHz with smooth gain ramping, pause/resume, monotonic `epoch: AtomicU64` stale-chunk gating, and 30 Hz level metering.

### 3.3 Live Voice Call (`src-tauri/src/audio/call/{mod,dsp,asr,tts,orchestrator}.rs`)

```mermaid
flowchart LR
    Mic["Native Mic\n16 kHz i16 (16 ms)"] --> DSP["velt-call-dsp Thread\nsonora AEC3+NS+AGC2+HPF\nearshot VAD + Pre-roll + Gates"]
    RenderTap["24 kHz Render Tap\n(RenderTapGate / PulseAudio)"] -->|"10 ms ref + delay_ms"| DSP
    DSP -->|"1280 B (40 ms) PCM16"| ASR["Fish Realtime ASR\nwss://.../v1/asr/realtime\n(MessagePack)"]
    ASR -->|"Draft / Committed /\nUserTurnTaken"| ORC["Call Orchestrator\n(orchestrator.rs)"]
    ORC -->|"Ask { voice_mode: true }"| LLM["Assistant + Provider\n(VOICE_CALL_PROMPT)"]
    LLM -->|"TurnLifecycle::Delta /\nAnswerReset / Complete"| Filter["StreamSpeechFilter\n(filter.rs)"]
    Filter -->|"Chunks + flush"| TTS["Fish Live TTS\nwss://.../v1/tts/live\n(MessagePack)"]
    TTS -->|"24 kHz PCM16"| Spk["velt-speaker Thread\n(SpeakerHandle, epoch, ducking)"]
    Spk --> RenderTap
    Spk --> Out["Native Speaker"]
```

- **Startup & teardown:** `start_voice_call` validates the profile, loads the Fish key, connects ASR WS, and opens `CaptureStream` **before** `SpeakerHandle` (required for Bluetooth HFP profile switching, `ISS-13`), committing `ConnectingCall → ActiveCall` atomically so mid-connect cancellation never leaks an open mic (`ISS-16`). Idle auto-stop = **180 s** (`VOICE_IDLE_TIMEOUT`); hard cap = **1800 s** (`VOICE_MAX_SESSION`, `ISS-17`).
- **Spoken prompting (`provider/request.rs`):** Appends `VOICE_CALL_PROMPT` (2–4 plain spoken sentences, match user's language, 1-sentence code summary) + optional `EXPRESSIVE_CUES_PROMPT` across OpenAI, Anthropic, OpenRouter, and Compatible routes. Spoken turns appear in `#feed` with a `"Spoken · m:ss"` badge.
- **Hands-Free & PTT gating (`call/dsp.rs`):**
  - `HandsFreeSendGate` requires five consecutive voiced frames (80 ms) to begin sending. It uses a 300 ms pre-roll, ~1.84 s speech hangover (`115` frames), plus commit-wait covering Fish's `5000 ms` `silence_timeout_ms` (measured in *received* audio, so trailing frames must continue streaming until `asr_turn_open` clears).
  - `PushToTalk`: streams while held + `14`-frame (`224 ms`) post-roll → `Finalize`. Switching `Auto ↔ PTT` mid-call currently reconnects the ASR WS with a 16-frame buffer.
  - **Barge-in (`enable_barge_in`):** Ducks speaker to `0.38×` (`-8 dB`) after 6 consecutive strong-voice frames (`96 ms`, score `>= 0.72`) and triggers a local hard interrupt after 32 frames (`512 ms`); also supports server-side `UserTurnTaken`, PTT press, and manual Interrupt (`Esc` / `Ctrl/Cmd+.`). When barge-in is off, `NoBargeInGate` suppresses mic forwarding during playback + a 256–480 ms acoustic tail.
- **Turn filtering** uses Fish's final user-turn flag and `filter::has_call_content`. Empty text and isolated sounds such as “mm”, “ss” and “p” clear the pending caption before any model request. Short replies and numbers remain eligible. Dictation keeps its own behavior.
- **Hang up** accepts standalone commands such as “cuelga” or “hang up” after transcription. For clear sign-offs the model can request `end_call` on a voice turn that allows functions. The orchestrator releases capture and waits for the corresponding speech generation to drain, fail or be interrupted. [Implementation and verification](../../fast_view/08-voice-calls.md).
- **Non-streaming & tool-reset resilience:** Handles `TurnLifecycle::AnswerReset` (`ISS-14`), non-streaming / OpenRouter fallback via `Complete` (`ISS-15`), and `broadcast::RecvError::Lagged` via snapshot reconciliation.

---

## 4. Native Audio I/O & DSP Invariants

| Platform | Backend (`src-tauri/src/audio_io/`) | Key Engineering Details |
| --- | --- | --- |
| **Linux** | Runtime `libloading 0.9` of `libpulse-simple.so.0` (streams) & `libpulse.so.0` (device list) | **Zero build-time `-dev` audio deps**, AppImage-safe (never bundles `libasound.so.2`), native PipeWire (`pipewire-pulse`) without ALSA stderr spam, filters `.monitor` sources, dynamic `pa_simple_get_latency`, 5 ms linear fade + 5 ms silence on `flush_with_fade`, render tap at `write_until` (backlog limits: `120 ms` max / `40 ms` target). |
| **macOS** | `cpal 0.18` (CoreAudio) | Custom box-average capture decimation (`HW→16k`) & linear playback interpolation (`24k→HW`), ~166 ms playback ring buffer, 6 ms linear fade, `RenderTapGate` (suppresses idle silence, 10 ms tail, `40 ms` max / `10 ms` target backlog), `Info.plist` (`NSMicrophoneUsageDescription`, verified by `plutil` in CI) + `Entitlements.plist` (`com.apple.security.device.audio-input`). |
| **Windows** | `cpal 0.18` (WASAPI) | Dedicated short-lived `"velt-win-audio"` COM threads (`run_com_op`) isolating WASAPI from Tokio's `spawn_blocking` pool (`RPC_E_CHANGED_MODE` prevention); supports all 9 `cpal::SampleFormat`s; `WakeSignal` (`Mutex` + `Condvar`) event-driven wakeups; maps `0x80070005` (`E_ACCESSDENIED`) to `error.mic_permission`; shares `RenderTapGate` and 6 ms fade. |

### `sonora` WebRTC APM Invariants (`call/dsp.rs`)
1. Always feed `sonora` continuous 1:1 `10 ms` capture (`160` @ 16 kHz) and render (`240` @ 24 kHz, internally resampled by `sonora`'s `PushSincResampler`) frames — even while muted (`set_capture_output_used(!is_muted)`) — to prevent `RenderUnderrun` instability.
2. Always configure `GainController2` explicitly with `AdaptiveDigital` (headroom 5 dB, max gain 30 dB, initial 6 dB, noise floor `-50 dBFS`); `GainController2::default()` is a no-op.
3. Compute effective AEC3 stream delay as `(playback_latency_ms + capture_latency_ms - queued_render_ms).clamp(0, 400)`.
4. Never push idle silence into the render tap (`RenderTapGate` gates active playout only).
5. Zero `.unwrap()` in audio/DSP/WS paths (`Cargo.toml` sets `panic = "abort"`).

---

## 5. `AudioSettings` Schema (`version: 1` Compatible)

Stored under `settings.audio` with `#[serde(default, deny_unknown_fields)]` ([`crates/velt-core/src/audio/settings.rs`](../../../crates/velt-core/src/audio/settings.rs)):

- **TTS:** `tts_model` (`"s3-pro"`), `tts_latency` (`"balanced"`), `voice_id` (`""`), `voice_name` (`""`), `tts_speed` (`1.0`, `0.7..=1.5`), `drama_temperature` (`0.7`), `drama_top_p` (`0.7`), `expressive_cues` (`false`).
- **Dictation:** `stt_language` (`None`), `dictation_mode` (`"toggle"`), `dictation_shortcut` (the effective first-run value is `disabled` in the UI and API), `dictation_silence_ms` (`1800`, `800..=5000`), `dictation_sounds` (`true`), `auto_send_dictation` (`false`).
- **Voice Call & Devices:** `voice_input_mode` (`"hands_free"`), `echo_cancellation` (`true`), `barge_in` (`true`), `stop_mic_on_hide` (`true`), `input_device` (`None`), `output_device` (`None`).
- **Settings compatibility** — Velt 0.1.9 validates the nested audio object strictly. The optional top-level `dictation_button_only` preference disables the effective shortcut while retaining the last supported chord in `audio.dictation_shortcut`. New settings start with the button only. Previously saved settings that lack the flag keep their own shortcut. An older build still uses the stored chord and can drop newer preferences if it rewrites the file.
- **Credential slot:** Vault/session slot `"fish-audio"` (`SettingsView.fish_audio_key_state: "saved" | "session" | "missing"`).
