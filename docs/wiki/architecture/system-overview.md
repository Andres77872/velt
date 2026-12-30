# Velt architecture

The application has one Rust entry point in [native/src/main.rs](../../../native/src/main.rs). GPUI supplies the window and rendering APIs. GPUI Kit supplies the controls, text views and theme. Both names distributed for Velt use the same code.

## Where to make changes

| Area | Entry points | Responsibility |
| --- | --- | --- |
| Application | [main](../../../native/src/main.rs), [engine](../../../native/src/engine.rs) | Create the GPUI application, own Tokio services, route activation and shut down audio. |
| UI | [Panel](../../../native/src/panel.rs), [views](../../../native/src/panel/), [style](../../../native/src/style.rs) | Draw the panel, settings, transcript and editor. |
| OS integration | [instance](../../../native/src/instance.rs), [shortcuts](../../../native/src/shortcuts.rs), [notifications](../../../native/src/notifications.rs), [Linux tray](../../../native/src/tray.rs), [Windows and macOS tray](../../../native/src/tray_native.rs) | Keep one resident per profile and return launches, hotkeys and menu choices to the main thread. |
| Desktop services | [velt-desktop](../../../crates/velt-desktop/src/) | Vault adapters, device I/O, voice orchestration and updater. |
| Domain logic | [velt-core](../../../crates/velt-core/src/) | Profiles, secrets, sessions, providers, attachments, tools, voice wire formats, skills, commands and update integrity. |
| Distribution | [assets](../../../assets/), [packaging](../../../scripts/release-assets.py), [workflow](../../../.github/workflows/release.yml) | Icons, desktop entries, platform metadata, native packaging and verified release assembly. |

## Window lifetime

1. Parse the arguments before accessing user data. Version, help and font license queries exit without opening a window. Resolve portable storage, then acquire the profile lock. On Windows the GUI executable attaches to the parent console for terminal output.
2. A second launch sends a bounded request over a local socket. Windows uses an AF_UNIX stream and Unix uses datagrams. The Linux message can include a compositor activation token. Only the owner of the lock removes a stale socket.
3. The first process creates the application and registers the tray and shortcuts on the UI thread. The engine owns the assistant, audio service, update service and a Tokio runtime. A background launch waits for an activation before opening its first window.
4. An ordinary launch opens the full panel. `--show` toggles quick entry when the session permits it. `--call`, `--settings` and `--updates` open the corresponding view. `--stop-mic` stops audio, and `--quit` ends the resident process. Closing a window hides it.
5. Windows, macOS and X11 can reuse the window. Wayland can recreate the surface, so the engine keeps the conversation, draft, editor selection, skill and reference choices independently of the surface. The application uses explicit quit mode.

## UI and service events

```mermaid
flowchart LR
  A[Keyboard, CLI and tray] --> B[GPUI application]
  B --> C[Panel]
  C --> D[Assistant]
  C --> E[Desktop services]
  D --> F[Model and search providers]
  E --> G[Voice, devices, vault and releases]
  D --> H[Bounded UI wakeup]
  E --> H
  H --> C
```

Chat operations use the typed `Assistant` API. Network requests run on the runtime and blocking file, device or vault operations use workers. The view receives a coalesced wakeup and reads a fresh snapshot when the chat is dirty. Audio meter changes avoid cloning the transcript. The tray has an independent refresh channel. Completion notices contain a localized generic message, and opening the panel dismisses the notice.

## Configuration and compatibility

[Identity](../../../native/src/identity.rs) selects the installed profile from the executable name. [Storage](../../../native/src/storage.rs) opens the existing settings in place. The standard profile is `io.velt.desktop`. Existing `velt-gpui` binaries and raw downloads ending in `_gpui` use `io.velt.gpui`. A first launch of the compatibility profile can import the standard settings and library once. Standard launches never merge or overwrite a compatibility profile.

[Portable mode](../../../native/src/portable.rs) takes precedence for storage. The dedicated Windows build, `--portable` or a regular sibling file named `velt.portable` selects `velt-data`. Velt checks that it is a writable directory and rejects a symbolic link. OS credentials remain in the vault. The portable instance namespace is tied to its data directory.

## Local verification

```sh
cargo run --locked -- --version
cargo check --locked --workspace --all-targets
cargo test --locked --workspace
cargo test --locked -p velt --features portable
python3 scripts/verify-native.py
```

The graph check examines each release target. Cross-target type checks alone cannot verify device permissions, Metal or Direct3D rendering, an installer or the native menu loop. See [platform notes](../guides/platform-quirks.md), [the interface](frontend-and-ux.md), [voice](voice-and-audio.md) and [release checks](updates-and-releases.md).
