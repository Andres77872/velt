# Velt

Velt is a keyboard-first desktop assistant with two clients, Tauri and native Rust with GPUI. Both support quick conversations, screenshots and file attachments, reusable Markdown skills, and cited web answers using your own API keys.

## Features

- **Fast floating panel:** Toggle Velt open and hidden from anywhere with `Ctrl+Shift+Space` (hides when you switch to another app unless something is typed or in progress; turn that off in **Settings → General**, or pin it with **Keep always in front**) while preserving your active session in memory.
- **Bring your own provider:** Connect **OpenAI**, **Anthropic**, **OpenRouter**, or any **OpenAI-compatible** endpoint (Chat Completions or Responses API) with dynamic model catalog loading or manual model IDs.
- **Screenshots & attachments:** Paste screenshots from the clipboard, drag and drop files onto the panel, or attach images and text files directly.
- **Cited web search:** Use hosted OpenAI/Anthropic web search or connect **Brave Search**, **Serper.dev**, **Exa**, or **Tavily** for tool-driven web answers with clickable citations.
- **Quick prompt commands (`#`):** Built-in one-shot text commands (`#toes`, `#toen`, `#explain`, `#rewrite`, `#extend`, `#fix`, `#shorten`, `#define`) plus custom user commands with fuzzy/alias/frecency autocomplete, fast isolated execution, and in-place editing/reset in **Settings → Commands**.
- **Reusable skills (`/`):** Create, edit, and import `SKILL.md` prompts with optional Markdown reference files and activate them per turn.
- **Voice Mode (Fish Audio):** Opt-in dictation (`transcribe-2-pro`), per-reply Read-Aloud, and low-latency hands-free or push-to-talk Voice Calls (`transcribe-stream-2` + `s3-pro`, `drama-3`, or `s3-pro-free`) with local WebRTC echo cancellation (`sonora`), neural VAD (`earshot`), and automatic same-language replies.
- **Secure local credentials:** API keys are stored in your OS credential store (Secret Service on Linux, Keychain on macOS, Windows Credential Manager on Windows) or kept in memory for the current session only.
- **Bilingual UI:** Switch between **English** and **Español** directly from Settings.

---

## Install

### Quick install (Tauri)

Install or upgrade to the latest GitHub release:

**Linux & macOS:**

```bash
curl -sSL https://raw.githubusercontent.com/Andres77872/velt/master/scripts/install.sh | bash
```

**Windows (10/11, `amd64` — PowerShell):**

```powershell
irm https://raw.githubusercontent.com/Andres77872/velt/master/scripts/install.ps1 | iex
```

This downloads the latest release archive from GitHub Releases, verifies its SHA-256 checksum, and installs:

- **Linux (`amd64`):** `~/.local/bin/velt` along with the desktop entry and icons under `~/.local/share/`.
- **macOS (`arm64` & `amd64`):** `Velt.app` in `/Applications` (or `~/Applications` if `/Applications` is not writable) and a CLI symlink at `~/.local/bin/velt`.
- **Windows (`amd64`):** `%LOCALAPPDATA%\Programs\Velt\velt.exe`, a Start Menu shortcut, and a user `PATH` entry.

Re-run the same command at any time to check for updates—if GitHub has a newer version it upgrades automatically; if you are already up to date (or on a newer version), it does nothing.

Verify:

```sh
velt --version
```

### Download a prebuilt release

The [release workflow](.github/workflows/release.yml) builds both clients for the same version. Choose the package for your desktop in [GitHub Releases](https://github.com/Andres77872/velt/releases). The Tauri packages keep their original names. Look for `_gpui` to install the native client alongside Tauri.

| Platform | Tauri packages | GPUI packages |
| --- | --- | --- |
| Linux x86-64 | DEB, AppImage, tar.gz | `velt_<version>_linux_amd64_gpui.tar.gz` or the standalone file without `.tar.gz` |
| macOS 13+ (Apple Silicon or Intel) | DMG, tar.gz | `velt_<version>_darwin_<arch>_gpui.dmg` or `.tar.gz`, with `Velt GPUI.app` |
| Windows x86-64 | NSIS, ZIP, portable EXE | `velt_<version>_windows_amd64_gpui.zip` or `.exe` |

Use `arm64` for Apple Silicon and `amd64` for Intel. Compare downloads against `velt_<version>_checksums.txt`. The GPUI app on macOS is ad hoc signed without Apple notarization. The Windows GPUI executable is unsigned and stores its configuration in your user profile.

### Tauri installation by platform

#### Linux (`amd64`)

- **Debian / Ubuntu (`.deb`):**
  ```sh
  sudo apt install ./velt_<version>_linux_amd64.deb
  ```
- **AppImage (`.AppImage`):**
  ```sh
  chmod +x ./velt_<version>_linux_amd64.AppImage
  ./velt_<version>_linux_amd64.AppImage
  ```
- **Portable archive (`.tar.gz`):**
  ```sh
  tar -xzf velt_<version>_linux_amd64.tar.gz
  ./velt_<version>_linux_amd64/velt
  ```

#### macOS (13+, Apple Silicon `arm64` & Intel `amd64`)

- **Disk image (`.dmg`):** Open `velt_<version>_darwin_<arch>.dmg` and drag **Velt** into **Applications**.
- **Archive (`.tar.gz`):** Extract `velt_<version>_darwin_<arch>.tar.gz` and open `Velt.app`.

#### Windows (10/11, `amd64`)

- **Installer (`_setup.exe` — Recommended):** Run `velt_<version>_windows_amd64_setup.exe`. Installs for the current user without administrator privileges, adds a Start Menu shortcut, and installs Microsoft Edge WebView2 automatically if needed.
- **Portable executable (`_portable.exe`):** Place `velt_<version>_windows_amd64_portable.exe` in any writable folder (or USB drive) and run it directly—no installation or extraction needed. Settings, skills, and WebView2 cache stay in a `velt-data\` folder next to the `.exe` (API keys use Windows Credential Manager or session-only memory; requires Microsoft Edge WebView2, preinstalled on Windows 11 and most Windows 10 systems).
- **Archive (`.zip`):** Extract `velt_<version>_windows_amd64.zip` anywhere and run `velt.exe` (uses your standard Windows user profile directories, or pass `--portable` / create an empty `velt.portable` file beside `velt.exe` to use `velt-data\`).

> **Windows SmartScreen notice:** Releases are currently unsigned. On first launch, Windows Defender SmartScreen may warn about an unrecognized app—click **More info** and then **Run anyway**.

### Build from source

**Prerequisites:** Rust 1.95+ and Node.js 22.12+.

- **macOS:** Install Xcode Command Line Tools (`xcode-select --install`).
- **Windows:** Install **Visual Studio Build Tools** with the *Desktop development with C++* workload (WebView2 is preinstalled on Windows 11 and most Windows 10 systems).
- **Ubuntu / Debian:** Install the desktop development libraries:
  ```sh
  sudo apt install build-essential curl file \
    libwebkit2gtk-4.1-dev libgtk-3-dev libdbus-1-dev \
    libayatana-appindicator3-dev librsvg2-dev libssl-dev
  ```

**Run in development mode:**

```sh
npm ci
./scripts/dev.sh          # Linux / macOS
```

```powershell
npm ci
.\scripts\dev.ps1         # Windows (PowerShell)
```

**Build release bundles locally:**

```sh
./scripts/build.sh        # Linux / macOS
```

```powershell
.\scripts\build.ps1       # Windows (NSIS installer + .zip + portable .exe)
```

Or target specific bundles:

```sh
./scripts/build.sh --bundles deb
./scripts/build.sh --bundles appimage
./scripts/build.sh --bundles tar
./scripts/build.sh --bundles dmg        # macOS
./scripts/build.sh --no-bundle          # Release binary only (target/release/velt)
```

```powershell
.\scripts\build.ps1 -Bundles nsis       # Windows NSIS installer
.\scripts\build.ps1 -Bundles portable   # Windows standalone portable .exe
.\scripts\build.ps1 -Bundles zip        # Windows .zip archive
.\scripts\build.ps1 -NoBundle           # Release binary only (target\release\velt.exe)
```

Built packages are placed under `target/release/bundle/`.

### Native client (GPUI)

Build from the `native` directory with `cargo build --locked --release`. This selects the toolchain in `native/rust-toolchain.toml`. Linux needs the fontconfig, Wayland, X11 and xkbcommon development packages listed in the release workflow. On Windows use the MSVC toolchain and a Windows SDK with `fxc.exe`. On macOS install Xcode.

On Linux, run `./scripts/gpui.sh` and `./scripts/run.sh --build` in separate terminals to use the native client and Tauri side by side. After building Tauri once, `./scripts/run.sh` reuses the binary. The [GPUI workspace](native/Cargo.toml) has its own Rust toolchain and lockfile. Both clients use [velt-desktop](crates/velt-desktop/src/lib.rs) for audio, the keyring and updates, and `velt-core` for assistant and provider logic.

- **Open** quick entry with `Ctrl+Shift+F12` and calls with `Ctrl+Shift+F11`. On Wayland the desktop portal controls global shortcuts. If unavailable, bind `velt-gpui --show` and `velt-gpui --call` to desktop shortcuts using the absolute path to the binary.
- **Configure** with `Ctrl+,`. GPUI imports the existing Velt preferences and libraries once, then saves its own under `io.velt.gpui`. A key saved by Tauri is readable by reference. Replacing or removing it in GPUI leaves the original intact. Session-only keys disappear on exit.
- **Use voice** with the microphone and call buttons or the Listen action on a reply. The default call engine combines Fish Audio recognition and synthesis with your selected chat model. Hands-free interruptions can pause playback while the recognizer confirms the new turn. Live 3 with Clara is experimental and bills the whole connected session, including silence. The input test runs locally. The tray lets you stop the microphone even when the panel is hidden. Use `--stop-mic` or `--quit` from a terminal.
- **Install for this user** with `./scripts/install-gpui.sh` to use a separate launcher and enable in-place updates on Linux x86-64. Other installs, including macOS and Windows, offer manual downloads of the matching GPUI package. The updater only offers versions that include a GPUI build for the current platform.
- **Compare** with `python3 scripts/compare-linux.py --wayland --services --frames` on GNOME, or `python3 scripts/compare-linux.py` for Xvfb. The services comparison uses a virtual desktop and private audio devices, verifies the real trays and update checks, and never sends audio for transcription. See the [setup, verification and results](docs/281226_interfaz_nativa_velt/SERVICIOS.md).

### Release verification

Pull requests to `master` and manual runs with `dry_run` check both clients without publishing. A push to `master` or a manual release from that branch tags the verified revision once all eight builds pass. The release includes `latest.json` and SHA-256 checksums. See the [release checklist](docs/281226_interfaz_nativa_velt/PUBLICACION.md) and the [interruption measurements](docs/281226_interfaz_nativa_velt/INTERRUPCIONES.md).

---

## How to Use

### 1. Connect a model

1. Open **Settings** (`Ctrl+,` on Linux/Windows or `Cmd+,` on macOS) and go to **Connections**.
2. Choose **OpenAI**, **Anthropic**, **OpenRouter**, or **OpenAI-compatible**.
3. Enter your API key (saved to the OS credential store by default, or enable **Use for this session** to keep it in memory until you quit).
4. Click **Load models** and pick one, or type a model ID. Picking a model turns on the capabilities it is known to support (images, function calling, provider web search).
5. Check **Model capabilities**, which you can always change, use **Test connection** to verify, and click **Save connection**.

### 2. Everyday shortcuts & controls

| Action | Shortcut / Command |
| --- | --- |
| Open or focus Velt | `Ctrl+Shift+Space` (configurable in **Settings → General**, or run `velt --show`) |
| Start hidden in tray | `velt --background` |
| Send message / New line | `Enter` / `Shift+Enter` |
| Dismiss menu, stop voice, or hide panel | `Escape` (closes menus/dialogs → stops dictation/speech/call → hides panel) |
| Start / finish dictation | `Ctrl+Shift+V` (Linux/Windows) / `Cmd+Shift+V` (macOS) (configurable in **Settings → Voice**) |
| Start a call or bring it to the front from any app | `Ctrl+Alt+Space` (`Control+Option+Space` on macOS), `velt --call`, or the tray |
| Open the call transcript | `Ctrl+J` / `Cmd+J` or **Transcript**. **Compact view** returns to the controls. |
| Start / end Voice Call with Velt focused | `Ctrl+Shift+L` (Linux/Windows) / `Cmd+Shift+L` (macOS) |
| Mute / unmute mic (in call) | `Ctrl+Shift+M` (Linux/Windows) / `Cmd+Shift+M` (macOS) |
| Interrupt assistant speech (in call) | `Ctrl+.` (Linux/Windows) / `Cmd+.` (macOS), or speak to barge in |
| Push-to-Talk (when PTT enabled) | Hold `Space` while in Voice Call |
| Open Settings | `Ctrl+,` (Linux/Windows) / `Cmd+,` (macOS) |
| Copy latest reply | `Ctrl+Shift+C` (Linux/Windows) / `Cmd+Shift+C` (macOS) |
| Zoom in / out / reset | `Ctrl`/`Cmd` + `+` / `-` / `0` |

> **Settings → General** lets you change the text and call shortcuts independently. Clear the call field and save to disable global voice activation. On Wayland, if the desktop cannot register a shortcut, assign `velt --show` or `velt --call` in the system keyboard settings.

### 3. Screenshots & attachments

- Paste an image directly into the composer, drag and drop image or text files onto the panel, or click **Attach** to pick a file or pull image/text content from the clipboard.
- Click an attached image chip to preview it at full resolution.
- Paste long text as it is: what doesn't fit in the question (16,000 characters) is added as an attachment, up to 96 KiB, and sent whole with it.
- Text files, up to 96 KiB each, are also sent whole. Later questions in the same chat send them again, so long files use more tokens; start a new chat when you no longer need them.
- On **Anthropic** connections, messages with 16 KiB of text or more go through its prompt cache: that text costs 25% more the first time, and a tenth of the usual price or less in questions asked within five minutes of the previous one.

### 4. Web search & citations

1. Open **Settings → Tools** and allow web search for your connection.
2. Select a search provider:
   - **Automatic:** Uses hosted OpenAI or Anthropic search when available, otherwise falls back to Brave Search.
   - **Brave Search**, **Serper.dev**, **Exa**, or **Tavily:** Add a saved or session key for that provider and make sure **Function calling** is enabled on your connection.
3. Turn search on or off with **Search** in the composer. If the connection has no way to search yet, the button opens the settings it needs.
4. Ask normally in the composer—the footer displays the active search provider, and answers that query the web include clickable source links.

### 5. Quick Prompt Commands (`#`) & Skills (`/`)

- **Quick commands (`#`):** Type `#` in the composer for fast one-shot text tasks (for example, `#toen epítome`, `#toes ...`, `#explain ...`, `#rewrite ...`, `#extend ...`, `#fix ...`, `#shorten ...`, `#define ...`). Commands run isolated with web search off by default for instant, concise output. Open **Settings → Commands** to edit built-ins (with 1-click Reset), disable them, pin a fast connection profile, import/export JSON, or add your own custom `#` commands.
- **Skills (`/`):** Open **Settings → Skills** to create, edit, import, or delete multi-step `SKILL.md` workflows with optional Markdown reference files, and activate them via `/` or `@`.

### 6. Voice Mode (Fish Audio)

1. Open **Settings → Voice** and save your **Fish Audio** API key (stored securely in your OS credential store or session memory).
2. Choose your TTS model:
   - **`s3-pro`** *(default)* — ultra-low-latency conversational call voice.
   - **`drama-3`** — rich, expressive voice with optional temperature/top-p tuning and expressive cues (`[warmly]`, `[laughs]`, etc.).
   - **`s3-pro-free`** — free tier for testing.
3. Optionally browse the **Fish Voice Catalog** (*Licensed*, *Community*, or *My voices*), preview voices, pick audio input/output devices, and test your microphone locally.
4. Use voice without leaving chat:
   - **Dictate:** Click the microphone icon in the composer (or press `Ctrl`/`Cmd+Shift+V`) to transcribe speech directly into the composer.
   - **Read Aloud:** Click **Listen** under any completed assistant reply to stream speech with pause/resume and stop controls.
   - **Voice Call** opens from the phone button or the global call shortcut. It starts the microphone when the connection and Fish Audio key are configured. Repeat the global shortcut to return to the call. Switch between hands-free and push-to-talk, attach a file or open the transcript without reconnecting.
   - Say **“hang up”** or **“cuelga”** as a standalone command to end immediately after transcription. A model with function calling enabled can also use `end_call` for a clear sign-off and play a brief farewell.
   - Hands-free capture waits for 80 ms of voice and retains the start of each utterance. Velt filters isolated sounds such as “mm”, “ss” and “p” before asking the model. Audio can still reach Fish Audio for transcription. Use push-to-talk when other people are speaking nearby.

### 7. Language, session & local data

- Switch between **English** and **Español** in **Settings → General → Interface language**.
- Conversations live in memory for the current session; use **Stop**, **Retry**, **Copy**, or **New chat** inside the panel, and **Quit** to end the session.
- **Data locations:**
  - Settings & commands: OS application config directory (`$XDG_CONFIG_HOME/io.velt.desktop/{settings,commands}.json` on Linux, `~/Library/Application Support/io.velt.desktop/{settings,commands}.json` on macOS, `%APPDATA%\io.velt.desktop\{settings,commands}.json` on Windows).
  - Skills: `$XDG_DATA_HOME/io.velt.desktop/skills/` (default `~/.local/share/io.velt.desktop/skills/`) on Linux, `~/Library/Application Support/io.velt.desktop/skills/` on macOS, `%LOCALAPPDATA%\io.velt.desktop\skills\` on Windows.
  - Portable executable (`_portable.exe`, or `--portable` / sibling `velt.portable`): stores `settings.json`, `skills\`, and WebView2 data in `velt-data\` next to the executable.
  - API keys: OS credential store (Secret Service / macOS Keychain / Windows Credential Manager) unless set to session-only.
