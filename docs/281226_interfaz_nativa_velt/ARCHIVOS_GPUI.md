# Archivos de la migración a GPUI

[Guía y verificaciones](MIGRACION_GPUI.md) · [VEL-10](https://arz.youtrack.cloud/issue/VEL-10) · [Código anterior](https://github.com/Andres77872/velt/tree/30d5b6299f9138f99f81f24848cbe749ae6a5667)

El inventario recoge **224 rutas**. Se añadieron 29, se modificaron 99 y se retiraron 96. Los movimientos figuran en origen y destino. La comparación se hizo con el contenido al iniciar la migración, incluido el registro técnico preexistente de esta carpeta. El recuento es independiente de la selección de archivos en Git.

Los paquetes compilados están en el directorio local `target/release/`. No forman parte del código fuente. Se excluyen los archivos temporales, la caché de compilación, las credenciales y la documentación ajena al trabajo.

La publicación requiere los manifiestos y el toolchain de la raíz, el código de los tres paquetes de Rust, los recursos de `assets/`, los catálogos de `locales/`, los scripts y el workflow junto con la retirada del host anterior.

## Raíz del proyecto (5)

| Cambio | Ruta |
| --- | --- |
| Modificado | [`.gitignore`](../../.gitignore) |
| Modificado | [`Cargo.lock`](../../Cargo.lock) |
| Modificado | [`Cargo.toml`](../../Cargo.toml) |
| Modificado | [`README.md`](../../README.md) |
| Nuevo | [`rust-toolchain.toml`](../../rust-toolchain.toml) |

## Aplicación GPUI y GPUI Kit (36)

| Cambio | Ruta |
| --- | --- |
| Modificado | [`native/Cargo.toml`](../../native/Cargo.toml) |
| Modificado | [`native/build.rs`](../../native/build.rs) |
| Nuevo | [`native/fonts/OFL.txt`](../../native/fonts/OFL.txt) |
| Nuevo | [`native/src/clipboard.rs`](../../native/src/clipboard.rs) |
| Modificado | [`native/src/engine.rs`](../../native/src/engine.rs) |
| Nuevo | [`native/src/identity.rs`](../../native/src/identity.rs) |
| Nuevo | [`native/src/installation.rs`](../../native/src/installation.rs) |
| Modificado | [`native/src/instance.rs`](../../native/src/instance.rs) |
| Modificado | [`native/src/main.rs`](../../native/src/main.rs) |
| Nuevo | [`native/src/notifications.rs`](../../native/src/notifications.rs) |
| Modificado | [`native/src/panel.rs`](../../native/src/panel.rs) |
| Modificado | [`native/src/panel/attachments.rs`](../../native/src/panel/attachments.rs) |
| Modificado | [`native/src/panel/composer.rs`](../../native/src/panel/composer.rs) |
| Modificado | [`native/src/panel/feed.rs`](../../native/src/panel/feed.rs) |
| Nuevo | [`native/src/panel/keys.rs`](../../native/src/panel/keys.rs) |
| Modificado | [`native/src/panel/menus.rs`](../../native/src/panel/menus.rs) |
| Nuevo | [`native/src/panel/notice.rs`](../../native/src/panel/notice.rs) |
| Nuevo | [`native/src/panel/ranking.rs`](../../native/src/panel/ranking.rs) |
| Nuevo | [`native/src/panel/review.rs`](../../native/src/panel/review.rs) |
| Modificado | [`native/src/panel/settings.rs`](../../native/src/panel/settings.rs) |
| Modificado | [`native/src/panel/settings/audio.rs`](../../native/src/panel/settings/audio.rs) |
| Modificado | [`native/src/panel/settings/connections.rs`](../../native/src/panel/settings/connections.rs) |
| Modificado | [`native/src/panel/settings/general.rs`](../../native/src/panel/settings/general.rs) |
| Modificado | [`native/src/panel/settings/library.rs`](../../native/src/panel/settings/library.rs) |
| Nuevo | [`native/src/panel/settings/navigation.rs`](../../native/src/panel/settings/navigation.rs) |
| Nuevo | [`native/src/panel/settings/skill_editor.rs`](../../native/src/panel/settings/skill_editor.rs) |
| Modificado | [`native/src/panel/voice.rs`](../../native/src/panel/voice.rs) |
| Nuevo | [`native/src/portable.rs`](../../native/src/portable.rs) |
| Nuevo | [`native/src/right_ctrl.rs`](../../native/src/right_ctrl.rs) |
| Modificado | [`native/src/shortcuts.rs`](../../native/src/shortcuts.rs) |
| Modificado | [`native/src/storage.rs`](../../native/src/storage.rs) |
| Modificado | [`native/src/storage/tests.rs`](../../native/src/storage/tests.rs) |
| Modificado | [`native/src/style.rs`](../../native/src/style.rs) |
| Modificado | [`native/src/tray.rs`](../../native/src/tray.rs) |
| Modificado | [`native/src/tray_native.rs`](../../native/src/tray_native.rs) |
| Nuevo | [`native/src/wayland.rs`](../../native/src/wayland.rs) |

## Motor y servicios de escritorio (16)

| Cambio | Ruta |
| --- | --- |
| Modificado | [`crates/velt-core/Cargo.toml`](../../crates/velt-core/Cargo.toml) |
| Modificado | [`crates/velt-core/src/audio/fish/mod.rs`](../../crates/velt-core/src/audio/fish/mod.rs) |
| Modificado | [`crates/velt-core/src/commands/mod.rs`](../../crates/velt-core/src/commands/mod.rs) |
| Modificado | [`crates/velt-core/src/commands/store.rs`](../../crates/velt-core/src/commands/store.rs) |
| Modificado | [`crates/velt-core/src/config/credentials.rs`](../../crates/velt-core/src/config/credentials.rs) |
| Modificado | [`crates/velt-core/src/session/mod.rs`](../../crates/velt-core/src/session/mod.rs) |
| Modificado | [`crates/velt-core/src/session/types.rs`](../../crates/velt-core/src/session/types.rs) |
| Modificado | [`crates/velt-core/src/update/client.rs`](../../crates/velt-core/src/update/client.rs) |
| Modificado | [`crates/velt-core/src/update/install.rs`](../../crates/velt-core/src/update/install.rs) |
| Modificado | [`crates/velt-core/src/update/manifest.rs`](../../crates/velt-core/src/update/manifest.rs) |
| Modificado | [`crates/velt-core/src/update/mod.rs`](../../crates/velt-core/src/update/mod.rs) |
| Modificado | [`crates/velt-desktop/Cargo.toml`](../../crates/velt-desktop/Cargo.toml) |
| Modificado | [`crates/velt-desktop/src/audio/call/duplex/playback.rs`](../../crates/velt-desktop/src/audio/call/duplex/playback.rs) |
| Modificado | [`crates/velt-desktop/src/lib.rs`](../../crates/velt-desktop/src/lib.rs) |
| Modificado | [`crates/velt-desktop/src/updater.rs`](../../crates/velt-desktop/src/updater.rs) |
| Modificado | [`crates/velt-desktop/src/vault.rs`](../../crates/velt-desktop/src/vault.rs) |

## Textos en español e inglés (2)

| Cambio | Ruta |
| --- | --- |
| Modificado | [`locales/en.json`](../../locales/en.json) |
| Modificado | [`locales/es.json`](../../locales/es.json) |

## Identidad visual y metadatos de los instaladores (9)

| Cambio | Ruta |
| --- | --- |
| Nuevo | [`assets/Entitlements.plist`](../../assets/Entitlements.plist) |
| Nuevo | [`assets/Info.plist`](../../assets/Info.plist) |
| Nuevo | [`assets/icons/icon.icns`](../../assets/icons/icon.icns) |
| Nuevo | [`assets/icons/icon.ico`](../../assets/icons/icon.ico) |
| Nuevo | [`assets/icons/icon.png`](../../assets/icons/icon.png) |
| Nuevo | [`assets/icons/icon.svg`](../../assets/icons/icon.svg) |
| Nuevo | [`assets/linux/io.velt.desktop.desktop`](../../assets/linux/io.velt.desktop.desktop) |
| Nuevo | [`assets/linux/velt.desktop`](../../assets/linux/velt.desktop) |
| Nuevo | [`assets/windows/installer.nsi`](../../assets/windows/installer.nsi) |

## Compilación, publicación y verificación (19)

| Cambio | Ruta |
| --- | --- |
| Modificado | [`.github/workflows/release.yml`](../../.github/workflows/release.yml) |
| Modificado | [`scripts/_common.sh`](../../scripts/_common.sh) |
| Modificado | [`scripts/build.ps1`](../../scripts/build.ps1) |
| Modificado | [`scripts/build.sh`](../../scripts/build.sh) |
| Modificado | [`scripts/check.ps1`](../../scripts/check.ps1) |
| Modificado | [`scripts/check.sh`](../../scripts/check.sh) |
| Modificado | [`scripts/compare-linux.py`](../../scripts/compare-linux.py) |
| Modificado | [`scripts/desktop_services.py`](../../scripts/desktop_services.py) |
| Modificado | [`scripts/dev.ps1`](../../scripts/dev.ps1) |
| Modificado | [`scripts/dev.sh`](../../scripts/dev.sh) |
| Modificado | [`scripts/gpui.sh`](../../scripts/gpui.sh) |
| Modificado | [`scripts/install-gpui.sh`](../../scripts/install-gpui.sh) |
| Modificado | [`scripts/package-tar.sh`](../../scripts/package-tar.sh) |
| Modificado | [`scripts/package-zip.ps1`](../../scripts/package-zip.ps1) |
| Nuevo | [`scripts/package_linux.py`](../../scripts/package_linux.py) |
| Modificado | [`scripts/release-assets.py`](../../scripts/release-assets.py) |
| Modificado | [`scripts/run.sh`](../../scripts/run.sh) |
| Nuevo | [`scripts/verify-native.py`](../../scripts/verify-native.py) |
| Nuevo | [`scripts/verify-windows.ps1`](../../scripts/verify-windows.ps1) |

## Documentación y registros técnicos (26)

| Cambio | Ruta |
| --- | --- |
| Nuevo | [`docs/281226_interfaz_nativa_velt/ARCHIVOS_GPUI.md`](../../docs/281226_interfaz_nativa_velt/ARCHIVOS_GPUI.md) |
| Modificado | [`docs/281226_interfaz_nativa_velt/INTERRUPCIONES.md`](../../docs/281226_interfaz_nativa_velt/INTERRUPCIONES.md) |
| Modificado | [`docs/281226_interfaz_nativa_velt/LIVE3.md`](../../docs/281226_interfaz_nativa_velt/LIVE3.md) |
| Nuevo | [`docs/281226_interfaz_nativa_velt/MIGRACION_GPUI.md`](../../docs/281226_interfaz_nativa_velt/MIGRACION_GPUI.md) |
| Modificado | [`docs/281226_interfaz_nativa_velt/OPTIMIZACION_LLAMADAS.md`](../../docs/281226_interfaz_nativa_velt/OPTIMIZACION_LLAMADAS.md) |
| Modificado | [`docs/281226_interfaz_nativa_velt/PROTOTIPO.md`](../../docs/281226_interfaz_nativa_velt/PROTOTIPO.md) |
| Modificado | [`docs/281226_interfaz_nativa_velt/PUBLICACION.md`](../../docs/281226_interfaz_nativa_velt/PUBLICACION.md) |
| Modificado | [`docs/281226_interfaz_nativa_velt/SERVICIOS.md`](../../docs/281226_interfaz_nativa_velt/SERVICIOS.md) |
| Modificado | [`docs/281226_interfaz_nativa_velt/VIABILIDAD.md`](../../docs/281226_interfaz_nativa_velt/VIABILIDAD.md) |
| Modificado | [`docs/281226_interfaz_nativa_velt/VOZ.md`](../../docs/281226_interfaz_nativa_velt/VOZ.md) |
| Modificado | [`docs/design-system/README.md`](../../docs/design-system/README.md) |
| Modificado | [`docs/design-system/accessibility.md`](../../docs/design-system/accessibility.md) |
| Modificado | [`docs/design-system/components.md`](../../docs/design-system/components.md) |
| Modificado | [`docs/design-system/content.md`](../../docs/design-system/content.md) |
| Modificado | [`docs/design-system/foundations.md`](../../docs/design-system/foundations.md) |
| Modificado | [`docs/wiki/README.md`](../../docs/wiki/README.md) |
| Modificado | [`docs/wiki/architecture/frontend-and-ux.md`](../../docs/wiki/architecture/frontend-and-ux.md) |
| Modificado | [`docs/wiki/architecture/providers-and-agent-loop.md`](../../docs/wiki/architecture/providers-and-agent-loop.md) |
| Modificado | [`docs/wiki/architecture/system-overview.md`](../../docs/wiki/architecture/system-overview.md) |
| Modificado | [`docs/wiki/architecture/updates-and-releases.md`](../../docs/wiki/architecture/updates-and-releases.md) |
| Modificado | [`docs/wiki/architecture/voice-and-audio.md`](../../docs/wiki/architecture/voice-and-audio.md) |
| Modificado | [`docs/wiki/guides/decisions.md`](../../docs/wiki/guides/decisions.md) |
| Modificado | [`docs/wiki/guides/platform-quirks.md`](../../docs/wiki/guides/platform-quirks.md) |
| Modificado | [`docs/wiki/guides/security-and-secrets.md`](../../docs/wiki/guides/security-and-secrets.md) |
| Modificado | [`docs/wiki/roadmap/backlog-and-deferred.md`](../../docs/wiki/roadmap/backlog-and-deferred.md) |
| Modificado | [`docs/wiki/roadmap/voice-call-optimization.md`](../../docs/wiki/roadmap/voice-call-optimization.md) |

## Ajustes de formato de Rust 1.101 sin cambios funcionales (15)

| Cambio | Ruta |
| --- | --- |
| Modificado | [`crates/velt-core/src/audio/filter.rs`](../../crates/velt-core/src/audio/filter.rs) |
| Modificado | [`crates/velt-core/src/audio/fish/asr_ws.rs`](../../crates/velt-core/src/audio/fish/asr_ws.rs) |
| Modificado | [`crates/velt-core/src/audio/fish/tests.rs`](../../crates/velt-core/src/audio/fish/tests.rs) |
| Modificado | [`crates/velt-core/src/audio/types.rs`](../../crates/velt-core/src/audio/types.rs) |
| Modificado | [`crates/velt-core/src/commands/tests.rs`](../../crates/velt-core/src/commands/tests.rs) |
| Modificado | [`crates/velt-core/src/config/store.rs`](../../crates/velt-core/src/config/store.rs) |
| Modificado | [`crates/velt-core/src/provider/mod.rs`](../../crates/velt-core/src/provider/mod.rs) |
| Modificado | [`crates/velt-core/src/session/plan.rs`](../../crates/velt-core/src/session/plan.rs) |
| Modificado | [`crates/velt-core/src/session/tests.rs`](../../crates/velt-core/src/session/tests.rs) |
| Modificado | [`crates/velt-core/src/skills.rs`](../../crates/velt-core/src/skills.rs) |
| Modificado | [`crates/velt-core/src/update/tests.rs`](../../crates/velt-core/src/update/tests.rs) |
| Modificado | [`crates/velt-core/src/update/version.rs`](../../crates/velt-core/src/update/version.rs) |
| Modificado | [`crates/velt-core/src/util.rs`](../../crates/velt-core/src/util.rs) |
| Modificado | [`crates/velt-core/tests/audio.rs`](../../crates/velt-core/tests/audio.rs) |
| Modificado | [`crates/velt-core/tests/openrouter.rs`](../../crates/velt-core/tests/openrouter.rs) |

## Archivos retirados (96)

| Cambio | Ruta |
| --- | --- |
| Retirado | [`index.html`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/index.html) |
| Retirado | [`native/Cargo.lock`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/Cargo.lock) |
| Retirado | [`native/rust-toolchain.toml`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/rust-toolchain.toml) |
| Retirado | [`package-lock.json`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/package-lock.json) |
| Retirado | [`package.json`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/package.json) |
| Retirado | [`src-tauri/Cargo.toml`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/Cargo.toml) |
| Retirado | [`src-tauri/Entitlements.plist`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/Entitlements.plist) |
| Retirado | [`src-tauri/Info.plist`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/Info.plist) |
| Retirado | [`src-tauri/build.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/build.rs) |
| Retirado | [`src-tauri/capabilities/main.json`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/capabilities/main.json) |
| Retirado | [`src-tauri/icons/icon.icns`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/icons/icon.icns) |
| Retirado | [`src-tauri/icons/icon.ico`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/icons/icon.ico) |
| Retirado | [`src-tauri/icons/icon.png`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/icons/icon.png) |
| Retirado | [`src-tauri/icons/icon.svg`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/icons/icon.svg) |
| Retirado | [`src-tauri/linux/io.velt.desktop.desktop`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/linux/io.velt.desktop.desktop) |
| Retirado | [`src-tauri/src/commands/attachments.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/attachments.rs) |
| Retirado | [`src-tauri/src/commands/audio.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/audio.rs) |
| Retirado | [`src-tauri/src/commands/chat.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/chat.rs) |
| Retirado | [`src-tauri/src/commands/mod.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/mod.rs) |
| Retirado | [`src-tauri/src/commands/prompt_commands.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/prompt_commands.rs) |
| Retirado | [`src-tauri/src/commands/settings.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/settings.rs) |
| Retirado | [`src-tauri/src/commands/skills.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/skills.rs) |
| Retirado | [`src-tauri/src/commands/updates.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/updates.rs) |
| Retirado | [`src-tauri/src/desktop/clipboard.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/desktop/clipboard.rs) |
| Retirado | [`src-tauri/src/desktop/mod.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/desktop/mod.rs) |
| Retirado | [`src-tauri/src/desktop/pasteboard.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/desktop/pasteboard.rs) |
| Retirado | [`src-tauri/src/desktop/portal.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/desktop/portal.rs) |
| Retirado | [`src-tauri/src/desktop/spike.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/desktop/spike.rs) |
| Retirado | [`src-tauri/src/desktop/win_clipboard.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/desktop/win_clipboard.rs) |
| Retirado | [`src-tauri/src/lib.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/lib.rs) |
| Retirado | [`src-tauri/src/main.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/main.rs) |
| Retirado | [`src-tauri/src/notifications.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/notifications.rs) |
| Retirado | [`src-tauri/src/portable.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/portable.rs) |
| Retirado | [`src-tauri/src/state.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/state.rs) |
| Retirado | [`src-tauri/src/tray.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/tray.rs) |
| Retirado | [`src-tauri/src/updater/detect.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/updater/detect.rs) |
| Retirado | [`src-tauri/src/updater/mod.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/updater/mod.rs) |
| Retirado | [`src-tauri/src/voice.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/voice.rs) |
| Retirado | [`src-tauri/tauri.conf.json`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/tauri.conf.json) |
| Retirado | [`tsconfig.json`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/tsconfig.json) |
| Retirado | [`ui/assets/fonts/OFL.txt`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/assets/fonts/OFL.txt) |
| Retirado | [`ui/assets/fonts/geist-latin-wght-normal.woff2`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/assets/fonts/geist-latin-wght-normal.woff2) |
| Retirado | [`ui/assets/fonts/geist-mono-latin-wght-normal.woff2`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/assets/fonts/geist-mono-latin-wght-normal.woff2) |
| Retirado | [`ui/features/answer_actions.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/answer_actions.ts) |
| Retirado | [`ui/features/attachments.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/attachments.ts) |
| Retirado | [`ui/features/composer.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/composer.ts) |
| Retirado | [`ui/features/context.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/context.ts) |
| Retirado | [`ui/features/feed.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/feed.ts) |
| Retirado | [`ui/features/guide.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/guide.ts) |
| Retirado | [`ui/features/navigation.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/navigation.ts) |
| Retirado | [`ui/features/popovers.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/popovers.ts) |
| Retirado | [`ui/features/shortcuts.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/shortcuts.ts) |
| Retirado | [`ui/features/voice/call.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/voice/call.ts) |
| Retirado | [`ui/features/voice/chrome.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/voice/chrome.ts) |
| Retirado | [`ui/features/voice/dictation.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/voice/dictation.ts) |
| Retirado | [`ui/features/voice/read_aloud.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/voice/read_aloud.ts) |
| Retirado | [`ui/ipc/commands.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/ipc/commands.ts) |
| Retirado | [`ui/ipc/events.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/ipc/events.ts) |
| Retirado | [`ui/lib/audio_viz.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/lib/audio_viz.ts) |
| Retirado | [`ui/lib/command_matcher.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/lib/command_matcher.ts) |
| Retirado | [`ui/lib/dom.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/lib/dom.ts) |
| Retirado | [`ui/lib/i18n.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/lib/i18n.ts) |
| Retirado | [`ui/lib/markdown.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/lib/markdown.ts) |
| Retirado | [`ui/lib/skill_frontmatter.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/lib/skill_frontmatter.ts) |
| Retirado | [`ui/main.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/main.ts) |
| Retirado | [`ui/settings/context.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/settings/context.ts) |
| Retirado | [`ui/settings/panel.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/settings/panel.ts) |
| Retirado | [`ui/settings/tabs/commands.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/settings/tabs/commands.ts) |
| Retirado | [`ui/settings/tabs/connections.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/settings/tabs/connections.ts) |
| Retirado | [`ui/settings/tabs/general.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/settings/tabs/general.ts) |
| Retirado | [`ui/settings/tabs/skills.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/settings/tabs/skills.ts) |
| Retirado | [`ui/settings/tabs/tools.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/settings/tabs/tools.ts) |
| Retirado | [`ui/settings/tabs/voice.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/settings/tabs/voice.ts) |
| Retirado | [`ui/shell/app_message.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/shell/app_message.ts) |
| Retirado | [`ui/shell/blur_guard.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/shell/blur_guard.ts) |
| Retirado | [`ui/shell/dock.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/shell/dock.ts) |
| Retirado | [`ui/shell/launcher.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/shell/launcher.ts) |
| Retirado | [`ui/shell/status.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/shell/status.ts) |
| Retirado | [`ui/shell/template.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/shell/template.ts) |
| Retirado | [`ui/shell/theme.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/shell/theme.ts) |
| Retirado | [`ui/shell/updates.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/shell/updates.ts) |
| Retirado | [`ui/shell/window.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/shell/window.ts) |
| Retirado | [`ui/state/store.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/state/store.ts) |
| Retirado | [`ui/style.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/style.css) |
| Retirado | [`ui/styles/accessibility.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/accessibility.css) |
| Retirado | [`ui/styles/base.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/base.css) |
| Retirado | [`ui/styles/composer.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/composer.css) |
| Retirado | [`ui/styles/dialogs.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/dialogs.css) |
| Retirado | [`ui/styles/feed.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/feed.css) |
| Retirado | [`ui/styles/responsive.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/responsive.css) |
| Retirado | [`ui/styles/settings-tabs.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/settings-tabs.css) |
| Retirado | [`ui/styles/shell.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/shell.css) |
| Retirado | [`ui/styles/tokens.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/tokens.css) |
| Retirado | [`ui/styles/voice.css`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/styles/voice.css) |
| Retirado | [`ui/types.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/types.ts) |
| Retirado | [`vite.config.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/vite.config.ts) |
