# Desktop platform notes

The four release targets share [the native application](../../../native/src/main.rs). The window, notification, tray and audio backends depend on the host.

## Linux

- GPUI runs on X11 or Wayland. The application sets `io.velt.desktop` or `io.velt.gpui` as its app ID. The [Linux tray](../../../native/src/tray.rs) uses a StatusNotifierItem over D-Bus. On GNOME use a compatible AppIndicator extension. If there is no tray host, `velt --show`, `--settings`, `--stop-mic` and `--quit` work through the resident instance.
- [X11](../../../native/src/x11.rs) hides the existing window and requests the window manager's above state when pinned. Wayland destroys a hidden surface and restores the editor on its replacement. The compositor determines stacking on Wayland. Velt's pin keeps the panel open when focus moves.
- The Wayland shortcuts portal chooses which bindings can be registered. The active trigger description may differ from the requested keys. Configure a desktop shortcut to the absolute path of `velt --show` or `velt --call` as a fallback. The portal, launcher and tray can pass a single-use activation token to the mapped surface.
- The right Control binding checks the focused surface when GPUI reports a Control modifier change. Use **Voice → Dictation → Test shortcut** to verify it without starting a capture.
- [Linux audio](../../../crates/velt-desktop/src/audio_io/linux.rs) loads the PulseAudio libraries at runtime. With PipeWire, verify the Pulse compatibility service and the selected devices. Keep the audio callback independent from the GPUI render thread.
- Secret Service operations use the application's namespace and opaque credential ID. Velt reads only unlocked items. The virtual benchmark uses a profile without credential references and does not ask for an unlock.
- Run `python3 scripts/compare-linux.py --wayland --services --frames` on a GNOME development host with the AppIndicator extension, D-Bus, PipeWire, WirePlumber, the Pulse compatibility server, Pulse CLI tools, eSpeak NG, GStreamer, Python GI, dbus-python and psutil. An existing selected Velt profile supplies the non-secret UI values. The X11 path requires Xvfb, xauth and Python Xlib. Keep the benchmark on a private display. It uses the monitor of its own virtual sink for capture.

## macOS

Use an Apple Silicon runner for `aarch64-apple-darwin` and an Intel runner for `x86_64-apple-darwin`. The deployment target is 13.0. Build on a host that supports the pinned GPUI toolchain and Metal.

The application listens for Dock reopen events. AppKit window and status menu objects stay on the main thread. The microphone purpose string and audio-input entitlement come from [Info.plist](../../../assets/Info.plist) and [Entitlements.plist](../../../assets/Entitlements.plist). Preserve the bundle ID when upgrading. Verify permissions and notifications from the installed bundle in Applications. A command-line run does not exercise the same bundle behavior.

Both bundles are ad hoc signed. The updater offers a manual download. A launch from a mounted image or an App Translocation path shows guidance to move the application to Applications.

## Windows

Use the x64 MSVC toolchain, Windows SDK and NSIS. [build.rs](../../../native/build.rs) embeds the application icon and product version. The workflow locates the SDK's `fxc.exe` and passes `GPUI_FXC_PATH`. The installed GUI executable attaches to a parent console only for informational CLI commands.

The [NSIS script](../../../assets/windows/installer.nsi) installs for the current user. It registers the uninstall entry, application identity and Start Menu shortcut. Keep the installed EXE and `uninstall.exe` together. The PowerShell quick installer uses a different path under LocalAppData. Windows uses local stream sockets for single-instance requests and native notifications for hidden answers.

For portable installs, preserve the adjacent `velt-data` folder. A sibling `velt.portable` marker or the `--portable` option also enables the layout. The dedicated portable binary keeps its behavior after a rename. Credential Manager remains tied to the Windows account and machine. Moving a USB drive alone does not transfer saved keys.

## Verification before release

Confirm a fresh launch and upgrade with a pre-existing profile, global shortcuts, clipboard image and text, native picker and save dialogs, focus loss, close/reopen, hidden-answer notification, tray activation, voice permissions and clean quit. Test a real model and voice service only with authorized credentials. See the [release checklist](../architecture/updates-and-releases.md).
