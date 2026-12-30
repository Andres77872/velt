# Velt developer wiki

Velt builds one Rust desktop application with GPUI and GPUI Kit. Start with the [installation and local build guide](../../README.md) or the [native migration record](../281226_interfaz_nativa_velt/MIGRACION_GPUI.md).

## Architecture

| Page | What to look up |
| --- | --- |
| [System overview](architecture/system-overview.md) | Workspace, engine lifetime, profiles, CLI and verification commands |
| [Interface and interactions](architecture/frontend-and-ux.md) | GPUI views, editor state, chat, attachments and settings |
| [Providers and agent loop](architecture/providers-and-agent-loop.md) | Provider adapters, context budgets, search, skills and tools |
| [Voice and audio](architecture/voice-and-audio.md) | Devices, dictation, speech, default cascade and experimental Live 3 |
| [Updates and releases](architecture/updates-and-releases.md) | Target matrix, filenames, updater behavior, validation and rollback |

## Engineering guides

- [Security and secrets](guides/security-and-secrets.md) covers credential bindings, input handling and update integrity.
- [Platform notes](guides/platform-quirks.md) covers the window system, tray, keyboard, audio and package requirements.
- [Architecture decisions](guides/decisions.md) records the reasons behind the native client and shared services.
- [Design system](../design-system/README.md) describes the visual and interaction conventions.

## Earlier planning

The [voice optimization plan](roadmap/voice-call-optimization.md) and [deferred work](roadmap/backlog-and-deferred.md) capture the original planning context. For the shipped interruption behavior, consult the [real-call measurements](../281226_interfaz_nativa_velt/INTERRUPCIONES.md) and the [current implementation](../../crates/velt-desktop/src/audio/call/).
