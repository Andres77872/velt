# System Overview

Velt (`io.velt.desktop`, version `0.1.1`) is a keyboard-first desktop AI assistant built as a two-crate Rust workspace paired with a zero-framework TypeScript frontend rendered in the platform WebView via Tauri v2.

---

## 1. High-Level Architecture

Rust owns **all authoritative state**: conversation history, active streaming requests, API credentials, tool execution, skills on disk, audio hardware/DSP, and update state. The WebView is a strict projection that rehydrates from Rust snapshots and monotonic sequence numbers (`snapshot.sequence`), so hiding, throttling, or reloading the WebView never interrupts an in-flight turn or leaks secrets.

```mermaid
flowchart TB
    subgraph UI["WebView SPA (ui/) — Strict CSP, No Direct Network, No Secrets"]
        Shell["Shell & Theme\n(template, theme, dock, launcher, updates, status)"]
        Features["Features\n(feed, composer, popovers, attachments, shortcuts, voice/*)"]
        SettingsUI["Settings Panel (5 Tabs)\n(connections, skills, tools, voice, general)"]
        Store["appState + Typed IPC\n(store.ts, ipc/commands.ts, ipc/events.ts)"]
    end

    subgraph Host["Desktop Host (src-tauri/ — velt / velt_lib)"]
        Cmds["66 Tauri Commands\n(commands/*.rs) + Events & Binary Channels"]
        Desktop["Desktop Integration\n(portal, global shortcut, tray, OS clipboard)"]
        AudioHost["Audio Service & Native I/O\n(call/*, dictation, read_aloud, audio_io/*)"]
        UpdaterHost["Updater Service\n(updater/detect.rs, mod.rs)"]
        Vault["NativeVault\n(Keychain / Secret Service / CredManager)"]
    end

    subgraph Core["Headless Core (crates/velt-core/ — velt-core)"]
        Session["Session & Agent Loop\n(plan, runner, tools, probe, follow_ups)"]
        Providers["Providers & Search\n(OpenAI, Anthropic, OpenRouter, Compatible; Brave, Serper, Exa, Tavily)"]
        ConfigSkills["Config, Credentials, Skills, Attachments, Locale"]
        AudioCore["Audio Core\n(Fish REST/WS, WAV, StreamSpeechFilter, settings)"]
        UpdateCore["Update Core\n(SemVer, manifest, SHA-256 client, atomic install)"]
    end

    UI <-->|"JSON IPC, raw bytes, Channel<ArrayBuffer>, events"| Cmds
    Cmds --> Desktop
    Cmds --> AudioHost
    Cmds --> UpdaterHost
    Cmds --> Session
    Host --> Vault
    AudioHost --> AudioCore
    UpdaterHost --> UpdateCore
    Session --> Providers
    Session --> ConfigSkills
    ConfigSkills --> Vault
```

---

## 2. Repository & Crate Layout

| Path | Role | Notes |
| --- | --- | --- |
| [`Cargo.toml`](../../../Cargo.toml) | Cargo workspace (`edition = "2024"`, `resolver = "3"`) | Members: `crates/velt-core`, `src-tauri`. Release profile: `lto = true`, `opt-level = "s"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`. |
| [`crates/velt-core/`](../../../crates/velt-core/) | Headless core library (`velt-core`) | Zero GUI or OS-audio dependencies; compiles and runs tests completely headlessly. Modules: `attachments`, `audio/` (`fish/`, `filter`, `settings`, `types`, `wav`), `config/` (`credentials`, `profile`, `schema`, `store`), `http`, `locale`, `provider/` (`mod`, `parse`, `request`, `stream`, `types`), `search`, `session/` (`follow_ups`, `mod`, `plan`, `probe`, `runner`, `tools`, `types`), `skills`, `update/` (`client`, `install`, `manifest`, `mod`, `version`), `util`. |
| [`src-tauri/`](../../../src-tauri/) | Tauri v2 desktop host (`velt` / `velt_lib`) | Modules: `audio/` (`call/{asr,dsp,mod,orchestrator,tts}`, `dictation`, `earcon`, `meter`, `mic_test`, `mod`, `read_aloud`, `speaker`, `state`), `audio_io/` (`linux`, `macos`, `mod`, `render_tap`, `windows`), `commands/` (`attachments`, `audio`, `chat`, `mod`, `settings`, `skills`, `updates`), `desktop/` (`clipboard`, `mod`, `pasteboard`, `portal`, `win_clipboard`), `lib`, `main`, `state`, `tray`, `updater/` (`detect`, `mod`), `vault`. |
| [`ui/`](../../../ui/) | Vanilla TypeScript SPA | Zero frontend framework. Modules: `main.ts`, `types.ts`, `state/store.ts`, `ipc/{commands,events}.ts`, `lib/{audio_viz,dom,i18n,markdown,skill_frontmatter}.ts`, `shell/{app_message,dock,launcher,status,template,theme,updates,window}.ts`, `features/{attachments,composer,context,feed,popovers,shortcuts}.ts`, `features/voice/{call,chrome,dictation,read_aloud}.ts`, `settings/{context,panel}.ts`, `settings/tabs/{connections,general,skills,tools,voice}.ts`, `styles/*.css` (10 stylesheets), `assets/fonts/` (Geist & Geist Mono `.woff2`). |
| [`locales/`](../../../locales/) | Bilingual UI strings (`en.json`, `es.json`) | **774 keys** in each file, enforced for exact key and `{placeholder}` parity by unit tests in `crates/velt-core/src/locale.rs`. |
| [`scripts/`](../../../scripts/) | Build, check, dev, package & install scripts | Cross-platform shell & PowerShell pairs: `dev.{sh,ps1}`, `check.{sh,ps1}`, `build.{sh,ps1}`, `install.{sh,ps1}`, `package-tar.sh`, `package-zip.ps1`, `run.sh`, `_common.sh`. |
| [`.github/workflows/release.yml`](../../../.github/workflows/release.yml) | Multi-platform CI & GitHub Releases | Builds Linux (`ubuntu-22.04`), macOS (`arm64` + `amd64`), and Windows (`amd64`), generates SHA-256 checksums + `latest.json`, publishes atomically. |

---

## 3. Core Technology Stack (Locked Versions)

| Layer | Key Dependencies |
| --- | --- |
| **Desktop Host** | `tauri ~2.12.7` (`tray-icon`), `tauri-plugin-clipboard-manager 2.5`, `tauri-plugin-dialog 2.8`, `tauri-plugin-global-shortcut 2.4`, `tauri-plugin-opener 2.7`, `tauri-plugin-single-instance 2.5.5` (registered first in `src-tauri/src/lib.rs`). |
| **Async & Network** | `tokio 1`, `reqwest 0.12` (`rustls-tls`, `json`, `multipart`, `stream`), `eventsource-stream 0.2`, `tokio-tungstenite 0.30` (`rustls-tls-webpki-roots`), `rmp-serde 1.3`, `serde_bytes 0.11`. |
| **Core Data & Media** | `serde 1`, `serde_json 1`, `serde-saphyr 2.2` (budgeted YAML), `image 0.25` (`png`, `jpeg`, `webp`), `sha2`, `tempfile`, `zeroize 1.9`. |
| **Audio & DSP** | `sonora 0.3` (WebRTC AEC3 + NS + AGC2 + HPF), `earshot 2.0` (neural VAD), `ringbuf 0.6`; Linux `libloading 0.9` (PulseAudio/PipeWire), macOS & Windows `cpal 0.18`. |
| **OS Integrations** | Linux: `ashpd 0.14` (`global_shortcuts`), `gtk 0.18`, `secret-service 5.2` (`rt-tokio-crypto-rust`). macOS: `security-framework 3.7`, `objc2 0.6` + `objc2-app-kit 0.3` (`NSPasteboard` only). Windows: `windows 0.62` (Credential Manager, Clipboard/DataExchange, Shell, WinUI/Console). |
| **Frontend** | `@tauri-apps/api 2.12.0`, `typescript 5.9`, `vite 7.3` (target `["safari15", "chrome105"]`), `marked 16.4`, `dompurify 3.5`, `lucide 0.468`. |

---

## 4. Window, Launcher, Tray & CLI Lifecycle

- **Main window (`src-tauri/tauri.conf.json`):** `704×520` default (`minWidth: 420`, `minHeight: 350`), `decorations: false`, `visible: false`, `zoomHotkeysEnabled: true`, initial `backgroundColor: "#111315"` (dynamically synchronized with Light/Dark/System appearance by `ui/shell/theme.ts`).
- **Quick-entry launcher mode (`ui/shell/launcher.ts`, `ui/shell/window.ts`):** When the conversation is empty and no Settings/Voice/Update chrome is open, the panel shrinks into a compact one-row launcher window and expands seamlessly to full panel height once a message, attachment, popover, voice session, or dialog opens.
- **Resident tray (`src-tauri/src/tray.rs`):** Closing the window hides it to the tray (`CloseRequested` invokes `AudioService::on_panel_hidden()` so microphones never remain hot). Tray menu dynamically reflects active microphone state (`"Stop microphone"` + tooltip `"Velt · Listening"`) and update readiness (`"Update available"` / `"Restart to update"`). On Windows, left-clicking the tray icon reveals the panel.
- **CLI flags & single-instance (`src-tauri/src/main.rs`, `src-tauri/src/lib.rs`):**
  - `--version` / `-V` / `version` — prints the package version from `handle.package_info().version` (on Windows, attaches to parent console via `AttachConsole`) and exits.
  - `--show` — reveals/focuses the existing instance via `tauri-plugin-single-instance` (used by Wayland desktop shortcut bindings).
  - `--background` — starts hidden in the tray without revealing the window.
  - `--activation-token=<token>` — passes a Wayland XDG activation token to the running instance.

---

## 5. IPC Surface (76 Commands, Events & Binary Channels)

All frontend IPC calls go through [`ui/ipc/commands.ts`](../../../ui/ipc/commands.ts) and [`ui/ipc/events.ts`](../../../ui/ipc/events.ts). Commands are registered in [`src-tauri/src/lib.rs`](../../../src-tauri/src/lib.rs).

### Command Groups

| Group | Source File | Commands |
| --- | --- | --- |
| **Lifecycle (3)** | `commands/mod.rs` | `bootstrap`, `hide_panel`, `quit` |
| **Chat (8)** | `commands/chat.rs` | `draft`, `get_session`, `ask`, `retry`, `stop`, `new_chat`, `copy_text`, `open_citation` |
| **Attachments (9)** | `commands/attachments.rs` | `attach_file`, `attach_image` *(raw binary)*, `attach_paths`, `attach_text`, `get_attachment_image` *(raw `Response`)*, `clipboard_image`, `clipboard_text`, `clipboard_probe`, `remove_attachment` |
| **Settings (13)** | `commands/settings.rs` | `save_profile`, `select_profile`, `remove_profile`, `save_search_key`, `test_connection`, `test_connection_draft`, `list_models`, `set_shortcut`, `set_language`, `set_follow_ups`, `set_always_on_top`, `set_hide_on_blur`, `set_appearance` |
| **Prompt commands (7)** | `commands/prompt_commands.rs` | `list_commands`, `save_command`, `toggle_command`, `reset_command`, `delete_command`, `export_commands`, `import_commands` |
| **Skills (8)** | `commands/skills.rs` | `read_skill`, `save_skill`, `toggle_skill`, `import_skill`, `skill_reference`, `remove_skill_reference`, `delete_skill`, `export_skill` |
| **Updates (8)** | `commands/updates.rs` | `get_update_state`, `check_for_updates`, `set_auto_update_check`, `skip_update_version`, `install_update`, `cancel_update_download`, `restart_for_update`, `open_release_page` |
| **Audio / Voice (20)** | `commands/audio.rs` | `save_audio_settings`, `save_fish_audio_key`, `test_fish_audio_key`, `list_audio_devices`, `list_fish_voices`, `preview_voice`, `start_mic_test`, `stop_mic_test`, `start_dictation`, `stop_dictation`, `speak_turn`, `toggle_speech_pause`, `stop_speech`, `start_voice_call`, `stop_voice_call`, `set_voice_mute`, `set_call_input_mode`, `voice_ptt_press`, `voice_ptt_release`, `interrupt_voice` |

### Push Channels & Window Events

- **`assistant-event`** (`emit_to("main", ...)`): `Event::Snapshot` (full session state with monotonic `sequence`) and `Event::Delta` (incremental answer tokens).
- **`voice-event`**: `VoiceEvent` (`Snapshot`, `Caption`, `DictationResult`, `DictationCancelled`, `MicTestEnded`, `Error`).
- **`update-state`**, **`open-settings-updates`**, **`request-update-restart`**: updater state machine updates and tray-driven navigation/restart confirmation.
- **`shortcut-status`**, **`panel-revealed`**, **`panel-blur-hide`**: global shortcut state updates, focus-on-reveal notifications, and focus leaving the window, after which the page decides whether to hide it.
- **Native drag-drop**: `getCurrentWebview().onDragDropEvent(...)` feeding `attach_paths`.
- **Audio telemetry (`tauri::ipc::Channel<Response>`)**: 12-byte binary frames streamed at ~30 Hz for `start_mic_test`, `start_dictation`, `speak_turn`, and `start_voice_call` (avoiding JSON event flooding).

---

## 6. Local Data Paths

| Data | Linux | macOS | Windows |
| --- | --- | --- | --- |
| **`settings.json`** (`version: 1`, ≤ 512 KiB) | `$XDG_CONFIG_HOME/io.velt.desktop/settings.json` (`~/.config/...`) | `~/Library/Application Support/io.velt.desktop/settings.json` | `%APPDATA%\io.velt.desktop\settings.json` |
| **Skills** (`<name>/SKILL.md`, `references/*.md`) | `$XDG_DATA_HOME/io.velt.desktop/skills/` (`~/.local/share/...`) | `~/Library/Application Support/io.velt.desktop/skills/` | `%LOCALAPPDATA%\io.velt.desktop\skills\` |
| **API Keys** (`service = "io.velt.desktop"`) | Secret Service (D-Bus, DH encrypted) | macOS Keychain | Windows Credential Manager (`CredWriteW`) |
| **Quick Install stamp** | `$XDG_DATA_HOME/io.velt.desktop/.installed-version` | N/A (`Info.plist`) | N/A (PE `VersionInfo`) |

Conversations live exclusively in Rust RAM for the current process session (`SESSION_BYTES = 32 MiB`, `MAX_TURNS = 64`). See [Open Backlog & Deferred Blueprints](../roadmap/backlog-and-deferred.md#2-sqlite-saved-conversation-history-deferred-blueprint) for the deferred SQLite persistence design.

---

## 7. Local Development & Verification Workflow

```bash
# Linux / macOS
npm ci
./scripts/dev.sh               # Launch Vite + Tauri dev host
./scripts/check.sh             # Full check: cargo test --locked (workspace), tsc --noEmit, vite build, CSP inline-style audit
./scripts/check.sh --core-only # Headless velt-core tests + frontend checks (used in CI prepare job)
./scripts/build.sh             # Build platform bundles into target/release/bundle/
```

```powershell
# Windows (PowerShell)
npm ci
.\scripts\dev.ps1
.\scripts\check.ps1
.\scripts\build.ps1            # Builds NSIS installer + portable .zip
```

**Automated test coverage:** 110+ Rust unit and integration tests across `crates/velt-core` and `src-tauri` (114 compiled on Linux plus platform-specific macOS/Windows tests, plus `#[ignore]` live OpenRouter/Fish Audio suites in `crates/velt-core/tests/{openrouter,audio}.rs`), TypeScript strict typechecking, EN/ES locale parity verification, and a static grep gate forbidding any `style=` HTML attribute in `ui/**/*.ts`.
