# Velt

Velt is a keyboard-first desktop assistant written in Rust. Its floating panel uses GPUI and GPUI Kit on Linux, Windows and macOS. Bring your own API keys, ask a question, attach a screenshot or start a voice call. Press **F1** to find a shortcut.

## Install or upgrade

**Choose the standard Velt package to keep your current settings.** Quit Velt from the tray before replacing the application. Your connections, shortcuts, voice preferences, commands, skills and update settings stay in the same profile. Save any conversations you want to keep with **Export** before quitting.

The quick installers download the latest *published* release and verify its archive checksum. To try this checkout before a new release, use the [source build](#build-from-source).

### Linux and macOS

```sh
curl -sSL https://raw.githubusercontent.com/Andres77872/velt/master/scripts/install.sh | bash
```

Linux installs `~/.local/bin/velt`, the desktop entry and icons. macOS installs `Velt.app` into a writable Applications folder and adds a CLI symlink under `~/.local/bin`.

### Windows

```powershell
irm https://raw.githubusercontent.com/Andres77872/velt/master/scripts/install.ps1 | iex
```

The quick installer uses `%LOCALAPPDATA%\Programs\Velt`, creates a Start Menu shortcut and updates the user PATH. Check the installation in a new terminal with `velt --version`.

### Download packages

Find [GitHub Releases](https://github.com/Andres77872/velt/releases) and compare your download with `velt_<version>_checksums.txt`. Filenames start with `velt_<version>_<platform>`.

| Platform | Standard packages | Compatibility downloads |
| --- | --- | --- |
| `linux_amd64` | `.deb`, `.AppImage`, `.tar.gz` | `_gpui`, `_gpui.tar.gz` |
| `darwin_arm64` and `darwin_amd64` | `.dmg`, `.tar.gz` | `_gpui.dmg`, `_gpui.tar.gz` |
| `windows_amd64` | `_setup.exe`, `.zip`, `_portable.exe` | `_gpui.exe`, `_gpui.zip` |

- **Linux** supports Wayland and X11. Install the DEB with `sudo apt install ./<filename>.deb`, make the AppImage executable with `chmod +x`, or extract the tar archive and launch `velt`. Use `--appimage-extract-and-run` if FUSE is unavailable. The desktop needs a working Vulkan driver, XKB libraries and a PulseAudio-compatible server for voice.
- **macOS** uses `arm64` on Apple Silicon and `amd64` on Intel. Open the DMG and drag Velt to Applications, or extract the archive containing `Velt.app`. The build targets macOS 13. Packages use ad hoc signing and are not notarized.
- **Windows x64** offers a per-user installer with English and Spanish UI. You can also extract the ZIP and launch `velt.exe`. The dedicated portable EXE uses a writable `velt-data` folder beside the executable, even if you rename it. Windows builds are unsigned.
- **Existing GPUI profile** users can keep using `velt-gpui` or `Velt GPUI.app`. These downloads use the same native interface as the main package and keep `io.velt.gpui` separate. Retain the installed filename to keep that profile. Its initial shortcuts are `Ctrl+Shift+F12` and `Ctrl+Shift+F11`. On first launch only, it imports preferences and libraries from Velt. Imported vault references stay readable and key replacements remain local.

## Build from source

Use rustup with [the pinned toolchain](rust-toolchain.toml). The workspace has a single lockfile. Python 3.11+ is used for packaging and release verification.

- On macOS install Xcode and the command line tools. On Windows install Visual Studio Build Tools with Desktop development with C++, the Windows SDK shader compiler (`fxc.exe`) and NSIS 3 for installers.
- On Ubuntu or Debian install the build and packaging dependencies.

```sh
sudo apt install build-essential cmake pkg-config libssl-dev libfontconfig1-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev \
  libx11-dev libxcb1-dev libdbus-1-dev ca-certificates curl file \
  desktop-file-utils dpkg-dev squashfs-tools
```

Run these commands from the repository root on any platform.

```sh
cargo run --locked -- --show
cargo test --workspace --locked
cargo build --release --locked -p velt
```

| Task | Linux / macOS | Windows PowerShell |
| --- | --- | --- |
| Develop | `./scripts/dev.sh` | `.\scripts\dev.ps1` |
| Test workspace and portable mode | `./scripts/check.sh` | `.\scripts\check.ps1` |
| Build packages | `./scripts/build.sh` | `.\scripts\build.ps1` |
| Build executable only | `./scripts/build.sh --no-bundle` | `.\scripts\build.ps1 -NoBundle` |

Choose Linux packages with `--bundles deb,appimage,tar`. The optional `--bundles rpm` requires `rpmbuild`. On macOS use `--bundles app,dmg,tar`. On Windows use `-Bundles nsis,zip,portable`. Local packages go to `target/release/bundle`. The AppImage tools are downloaded on demand and verified against the digests in [package_linux.py](scripts/package_linux.py).

Use `./scripts/gpui.sh` to open the separate compatibility profile on Linux. `./scripts/install-gpui.sh` installs its launcher for the current user. Measure a build with `python3 scripts/compare-linux.py --wayland --services --frames` on GNOME. Add `--baseline /path/to/previous/velt` to compare against a local executable that shares this palette and layout. The frame probe recognizes the panel by its colors. The benchmark uses a private desktop and virtual audio, checks GitHub for updates and sends no voice to a provider.

### Release verification

The [workflow](.github/workflows/release.yml) runs the four native targets for PRs to `master`, pushes to `master` and manual runs. Use `dry_run` for verification without publishing. Publishing from `master` requires the complete matrix, archive inspection and checksum checks. See the [release guide](docs/wiki/architecture/updates-and-releases.md) for package contracts and rollback.

## How to Use

### 1. Connect a model

1. Open **Settings** (`Ctrl+,` on Linux/Windows or `Cmd+,` on macOS) and go to **Connections**.
2. Choose **OpenAI**, **Anthropic**, **OpenRouter**, or **OpenAI-compatible**.
3. Enter your API key (saved to the OS credential store by default, or enable **Use for this session** to keep it in memory until you quit).
4. Click **Load models** and pick one, or type a model ID. Picking a model turns on the capabilities it is known to support (images, function calling, provider web search).
5. Check **Model capabilities**, which you can always change, use **Test connection** to verify, and click **Save**.

### 2. Everyday shortcuts & controls

| Action | Shortcut / Command |
| --- | --- |
| Find a shortcut | `F1` or `Ctrl+?` |
| Open or focus Velt | `Ctrl+Shift+Space` (configurable in **Settings → General**, or run `velt --show`) |
| Start hidden in tray | `velt --background` |
| Focus suggestions / return to the editor | `Alt+↓` / `Alt+↑` or `Shift+Tab` |
| Send message / New line | `Enter` / `Shift+Enter` |
| Move between controls / activate one | `Tab` or `Shift+Tab` / `Enter` or `Space` |
| Dismiss menu, stop voice, or hide panel | `Escape` (closes menus/dialogs → stops dictation/speech/call → hides panel) |
| Start / finish dictation | `Ctrl+Shift+V` (Linux/Windows) / `Cmd+Shift+V` (macOS) (configurable in **Settings → Voice**) |
| New chat / Attach file | `Ctrl+N` / `Ctrl+O` or the equivalent with `Cmd` |
| Open the full panel from quick entry | `Ctrl+J` / `Cmd+J` |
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

Use `velt --settings`, `--updates`, `--stop-mic` and `--quit` to control the resident app. On Wayland, pinning keeps the window open on focus loss. The compositor controls whether it appears above other windows.

**New chat** keeps the previous conversation in memory until you replace or forget it. **Edit** copies a visible question to the draft. **Regenerate** asks for confirmation before requesting another answer. **Export** previews and saves only the selected question and response as Markdown.

### 3. Screenshots & attachments

- Paste an image directly into the composer, drag and drop image or text files onto the panel, or click **+** (**Add context**) to pick a file, take an image or text from the clipboard, or add a skill.
- Velt checks clipboard formats when the panel gains focus. On Wayland without an X11 bridge, choose **+ → Clipboard image**. Clipboard content is read only on an explicit paste or clipboard action.
- Click an attached image chip to preview it at full resolution.
- Paste long text as it is: what doesn't fit in the question (16,000 characters) is added as an attachment, up to 96 KiB, and sent whole with it.
- Text files, up to 96 KiB each, are also sent whole. Later questions in the same chat send them again, so long files use more tokens; start a new chat when you no longer need them.
- On **Anthropic** connections, messages with 16 KiB of text or more go through its prompt cache: that text costs 25% more the first time, and a tenth of the usual price or less in questions asked within five minutes of the previous one.

### 4. Web search & citations

1. Open **Settings → Tools** and allow web search for your connection.
2. Select a search provider:
   - **Automatic:** Uses hosted OpenAI or Anthropic search when available, otherwise falls back to Brave Search.
   - **Brave Search**, **Serper.dev**, **Exa**, or **Tavily:** Add a saved or session key for that provider and make sure **Function calling** is enabled on your connection.
3. Turn search on or off with the globe button in the composer. Its label shows the current state. If the connection has no way to search yet, the button opens the settings it needs.
4. Ask normally. Answers that query the web include clickable source links.

### 5. Quick Prompt Commands (`#`) & Skills (`/`)

- **Quick commands (`#`):** Type `#` in the composer for fast one-shot text tasks (for example, `#toen epítome`, `#toes ...`, `#explain ...`, `#rewrite ...`, `#extend ...`, `#fix ...`, `#shorten ...`, `#define ...`). Commands run isolated with web search off by default for instant, concise output. Open **Settings → Commands** to edit built-ins (with 1-click Reset), disable them, pin a fast connection profile, import/export JSON, or add your own custom `#` commands.
- **Skills (`/`):** Open **Settings → Skills** to create, edit, import, or delete multi-step `SKILL.md` workflows with optional Markdown reference files, and activate them via `/` or `@`.

Choose **More actions** to search commands and clipboard actions. Type to filter, use the arrows to select and press Enter. You can clear a command from the draft by clicking its label.

Use `/new` to start a chat and `/voice` when a call is available. Press Tab to complete a command and Enter to choose it. A zero-argument command can run immediately when confirmed with Enter.

### 6. Voice Mode (Fish Audio)

The default call engine uses Fish recognition, your selected chat model and Fish synthesis. **Live 3** is an experimental option in voice settings. It uses a separate duplex connection and can bill for connected time, including silence. The microphone test runs locally. You can stop capture from the tray even when the panel is hidden.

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
  - Portable executable (`_portable.exe`, or `--portable` / sibling `velt.portable`): stores `settings.json`, `commands.json`, `command_usage.json` and `skills\` in `velt-data\` next to the executable.
  - API keys: OS credential store (Secret Service / macOS Keychain / Windows Credential Manager) unless set to session-only.
