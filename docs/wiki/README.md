# Velt Developer Wiki

Developer documentation, architecture reference, technical decisions, security model, platform engineering guides, and active roadmaps for **Velt** (`io.velt.desktop`, current workspace version `0.1.1`).

> [!NOTE]
> The visual design system specification lives separately under [Design System](../design-system/README.md) and is maintained independently from this engineering wiki.

---

## Documentation Map

### Architecture (Shipped Features)

| Page | Covers |
| --- | --- |
| [System Overview](architecture/system-overview.md) | Workspace & crate layout, locked stack, headless `velt-core` vs `src-tauri` split, 66 Tauri IPC commands & events, window/launcher/tray lifecycle, and local dev/check workflow. |
| [Providers, Tools & Agent Loop](architecture/providers-and-agent-loop.md) | OpenAI Responses, Anthropic Messages, OpenRouter, and OpenAI-compatible adapters; bounded agent loop; attachments & image pipeline; 4 web search connectors + hosted search; `SKILL.md` skills; follow-ups; replay budgets. |
| [Frontend & UX Architecture](architecture/frontend-and-ux.md) | Modular vanilla TypeScript SPA, `appState` & sequence sync, streaming Markdown + `DOMPurify` pipeline, non-intrusive clipboard probing & drag-drop, scoped Settings (`runScoped`), keyboard/`Escape` contract, WCAG 2.1 AA & reflow rules. |
| [Voice & Audio Architecture](architecture/voice-and-audio.md) | Fish Audio verified wire protocol (`s3-pro`, `drama-3`, `s3-pro-free`, `transcribe-2-pro`, `transcribe-stream-2`), 4 dictation modes + earcons, Read-Aloud, Voice Call baseline, native OS audio I/O (`libloading` PulseAudio / CoreAudio / WASAPI), and `sonora` AEC3 / `earshot` VAD invariants. |
| [Updates & Releases](architecture/updates-and-releases.md) | Custom zero-plugin Rust SHA-256 updater, 10-variant `InstallKind` capability matrix, Linux rootless self-update vs macOS/Windows manual upgrade modals, `.github/workflows/release.yml`, install scripts, and rollback runbook. |

### Engineering Guides & Decisions

| Page | Covers |
| --- | --- |
| [Security, Secrets & Threat Model](guides/security-and-secrets.md) | OS credential vaults (macOS Keychain, Linux Secret Service, Windows Credential Manager), route-bound credential refs, CSP/DOMPurify sanitization boundary, untrusted skills/tools/attachments, Voice privacy & no-hot-mic invariants, and Updater threat posture (mitigated vs open). |
| [Platform Quirks & OS Engineering](guides/platform-quirks.md) | Hard-won Linux (Wayland portal, GTK clipboard, runtime `libloading` PulseAudio, Secret Service OS thread, AppImage), macOS (VoiceOver chord, `NSPasteboard`, TCC, CoreAudio, Gatekeeper/Keychain ACLs), and Windows (WASAPI COM isolation, `CredWriteW` chunking, Defender persist retry, SmartScreen, `AttachConsole`, reserved filenames) notes. |
| [Architecture Decisions & Research](guides/decisions.md) | Consolidated ADRs and product/platform research rationale explaining *why* Velt is built the way it is (Tauri v2 + headless Rust core, app-owned replay, cascaded vs native S2S voice, custom SHA-256 updater vs `tauri-plugin-updater`, runtime `libloading` vs `cpal` on Linux, manual capability checkboxes, `Ctrl+Shift+Space` migration). |

### Active Roadmaps & Deferred Blueprints

| Page | Covers |
| --- | --- |
| [Voice Call Optimization & Voice+Text Integration](roadmap/voice-call-optimization.md) | **Active, unimplemented engineering plan (Phases 0–4).** All 29 verified latency & Voice+Text findings (`F-01`–`F-29`), persistent WS transports & credential caching, call-mode LLM TTFT/speculation/DSP, Hybrid Call Dock, risk register (`VC-01`–`VC-16`), and validation suite. |
| [Open Backlog & Deferred Blueprints](roadmap/backlog-and-deferred.md) | Unimplemented roadmap items and preserved technical blueprints: Code Signing / Minisign / macOS Notarization playbook & traps, SQLite Saved History schema & recovery design, future MCP boundary, CI hardening, and tracked minor Audio & UI/UX gaps. |

---

## Current Capability Snapshot (`v0.1.1`)

| Area | Shipped Today | Open / Deferred |
| --- | --- | --- |
| **Desktop Host** | Linux (`amd64` `.deb`, `.AppImage`, `.tar.gz`), macOS 13+ (`arm64` & `amd64` `.dmg`, `.tar.gz`), Windows 10/11 (`amd64` NSIS `_setup.exe`, `.zip`); resident floating panel + one-row launcher mode + tray + global shortcut (`Ctrl+Shift+Space`). | Login autostart (`tauri-plugin-autostart`), `NSPanel` / Layer Shell escalation, OS code signing & notarization. |
| **Chat, Providers & Tools** | OpenAI (`Responses`), Anthropic (`Messages`), OpenRouter (`ChatCompletions`), Compatible (`ChatCompletions` / `Responses`); dynamic `/models` catalog with the capabilities each provider states; bounded agent loop; text files sent whole; hosted search + Brave / Serper / Exa / Tavily; image paste/drop/lightbox; `SKILL.md` skills; opt-in follow-ups; EN/ES (774 keys). | SQLite saved history, per-capability synthetic probes, OpenAI `web_search_call.action.sources`, bundled skills, MCP client, token/request-ID diagnostics. |
| **Voice Mode (Fish Audio)** | 4 dictation modes (`toggle`, `push_to_talk`, `hybrid`, `auto_stop`) + 6 shortcuts + earcons; per-reply Read-Aloud; Live Voice Call baseline (`sonora` AEC3+NS+AGC2+HPF, `earshot` VAD, per-OS render tap, MessagePack ASR & Live TTS); Voice Catalog browser. | [Voice Call Optimization & Voice+Text Plan](roadmap/voice-call-optimization.md) (Phases 0–4: persistent TTS WS, credential cache, call-mode LLM TTFT, Hybrid Call Dock, barge-in history sync); catalog language filter & visual expressive-cue strip. |
| **Updates & Distribution** | Custom Rust SHA-256 updater (`latest.json` + `checksums.txt`); atomic rootless `SelfUpdate` on Linux AppImage & Quick Install; guided manual upgrade modals on macOS & Windows; atomic draft-then-publish CI. | Minisign Ed25519 signing, macOS Developer ID notarization & self-update, Windows Authenticode signing, Linux `.deb` elevated upgrade, `ci.yml` split & Action SHA pinning, restart audio/portal cleanup. |
| **UI & Accessibility** | Modular vanilla TS SPA, Variant C Light/Dark/System themes (Geist fonts), block-level streaming Markdown + `DOMPurify`, scoped Settings (`runScoped`), WCAG 2.1 AA / 200% zoom reflow, zero inline `style=` CSP gate. | Minor `flashCopied` rapid-click bug, border contrast polish on 6 selectors, broader `Shortcut::from_str` tests, automated contrast/`axe-core` tests, manual screen-reader QA. |
