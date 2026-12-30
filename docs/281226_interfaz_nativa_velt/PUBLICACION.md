# Publicación de GPUI y Tauri

> **Registro histórico.** Esta etapa documenta las dos interfaces que se compararon. La [migración a GPUI](MIGRACION_GPUI.md) recoge el estado actual de la aplicación, los instaladores y las verificaciones.

[VEL-9](https://arz.youtrack.cloud/issue/VEL-9) · 29 de diciembre de 2026 · [Servicios de escritorio](SERVICIOS.md) · [Pruebas de llamada](INTERRUPCIONES.md)

El [flujo de GitHub Actions](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/.github/workflows/release.yml) genera una versión compartida. Cada cliente tiene sus propios archivos y su propio directorio de configuración. Los instaladores rápidos de Tauri conservan las rutas y los nombres que ya usaban. La primera publicación con los cambios sigue pendiente. El último manifiesto público consultado era [0.1.11](https://github.com/Andres77872/velt/releases/tag/v0.1.11) y anunciaba únicamente Tauri.

## Qué se publica

Cada nombre comienza con `velt_<versión>_<plataforma>`. Los sufijos de la tabla completan el nombre. Hay ocho compilaciones, 18 descargas y dos archivos de control.

| Plataforma | Tauri | GPUI | Runner |
| --- | --- | --- | --- |
| `linux_amd64` | `.deb`, `.AppImage`, `.tar.gz` | `_gpui`, `_gpui.tar.gz` | `ubuntu-22.04` |
| `darwin_arm64` | `.dmg`, `.tar.gz` | `_gpui.dmg`, `_gpui.tar.gz` | `macos-15` |
| `darwin_amd64` | `.dmg`, `.tar.gz` | `_gpui.dmg`, `_gpui.tar.gz` | `macos-15-intel` |
| `windows_amd64` | `_setup.exe`, `.zip`, `_portable.exe` | `_gpui.exe`, `_gpui.zip` | `windows-latest` |

La matriz usa [runners nativos de GitHub](https://docs.github.com/en/actions/reference/runners/github-hosted-runners). Las dos arquitecturas de Mac ejecutan sus propias pruebas. El soporte de esta entrega corresponde a los destinos que ya distribuía Velt.

- En **Linux** el binario directo permite que una instalación hecha con [el lanzador de GPUI](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/install-gpui.sh) se actualice en su sitio después de validar el SHA-256. El tar conserva el bit de ejecución. Las otras instalaciones ofrecen descarga manual.
- En **macOS** el paquete `Velt GPUI.app` contiene `velt-gpui`, icono y descripción de uso de micrófono. Se comprueba la arquitectura con `lipo`, se firma localmente con los permisos de audio y se verifican la firma y el DMG. Se usa firma ad hoc. No hay firma de distribución Developer ID ni notarización de Apple.
- En **Windows** GPUI compila los shaders con el SDK de Windows. El ejecutable lleva icono y versión de producto. Se ofrece solo y en ZIP, guarda datos en el perfil del usuario y no necesita WebView2. No se configuró una firma Authenticode. El instalador NSIS y la modalidad de datos portátiles siguen siendo de Tauri.

## Configuración y selección de actualizaciones

El [cliente GPUI](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/main.rs) conserva el identificador `io.velt.gpui` y Tauri conserva `io.velt.desktop`. La activación entre procesos, el menú de bandeja, las notificaciones, los atajos y el control de ventana se adaptan a cada sistema. En macOS y Windows los objetos del menú y los atajos se crean en el hilo de la interfaz. La importación inicial de credenciales conserva referencias. Las escrituras y eliminaciones de GPUI usan su propio espacio.

El [empaquetador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/release-assets.py) genera `latest.json` y `velt_<versión>_checksums.txt`. En el manifiesto se conservan versión, etiqueta, fecha, notas, enlace de publicación y `gpui_linux_amd64`. Los inventarios nuevos son `assets.gpui` y `assets.tauri`, con listas de nombres por plataforma. El [actualizador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/updater.rs) solo ofrece GPUI si encuentra el nombre exacto calculado con la versión, el sistema y la arquitectura actuales. Si no hay inventario acepta el campo anterior de Linux. Un enlace de GitHub sin inventario de GPUI tampoco activa la actualización nativa. En Mac ofrece el DMG y en Windows el ZIP.

## Flujo de verificación y publicación

1. Un pull request hacia `master` valida las dos interfaces. También se puede ejecutar **Actions → release → Run workflow** con `dry_run` activado. Los cambios exclusivos de `docs/` no disparan el flujo automático.
2. `prepare` verifica el núcleo y el frontend. Reutiliza una etiqueta semántica de la revisión, respeta una versión superior solicitada en `release_as` o calcula el siguiente parche desde las etiquetas descargadas. Las publicaciones de la rama principal se serializan.
3. Los trabajos de compilación usan la misma revisión y entregan ocho artefactos separados. GPUI utiliza el [toolchain de native](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/rust-toolchain.toml) y su fichero de dependencias bloqueadas. La variable `VELT_GPUI_VERSION` aplica la versión de esa ejecución.
4. `verify` valida el conjunto completo por cliente y plataforma antes de mezclarlo. Rechaza ausencias, ficheros inesperados, vacíos o duplicados, ejecutables ausentes y archivos de Mac con identidad o permisos de micrófono incorrectos. Comprueba las sumas y deja `verified-release` disponible durante siete días.
5. Solo `publish` obtiene permiso de escritura. Requiere `master`, la verificación completa y un push o ejecución manual sin `dry_run`. Comprueba otra vez las sumas, vincula la etiqueta a la revisión verificada y crea un borrador para una versión nueva. Toma las notas de la publicación, carga las descargas y las sumas, sube el manifiesto al final y marca la versión como pública y más reciente.

Las dependencias de Actions están fijadas por SHA. Se verificaron contra los repositorios oficiales de [checkout](https://github.com/actions/checkout/releases/tag/v7.0.1), [setup-node](https://github.com/actions/setup-node/releases/tag/v7.2.0), [setup-python](https://github.com/actions/setup-python/releases/tag/v7.1.0), [upload-artifact](https://github.com/actions/upload-artifact/releases/tag/v7.0.2), [download-artifact](https://github.com/actions/download-artifact/releases/tag/v8.0.2), [rust-cache](https://github.com/Swatinem/rust-cache/releases/tag/v2.9.3) y [rust-toolchain](https://github.com/dtolnay/rust-toolchain/tree/d915a31d3cb64096b97269d1c7dd6373c82e7d31).

## Validación del 29 de diciembre

| Comprobación | Resultado y alcance |
| --- | --- |
| Flujo | Pasaron actionlint 1.7.12 con ShellCheck 0.11.0, la sintaxis de 21 bloques Bash y el analizador de PowerShell 7.7.1 sobre los seis pasos de Windows y el script ZIP. También se contrastaron las entradas de los 29 pasos que utilizan acciones contra las definiciones fijadas. Se ejecutó el cálculo de etiqueta en solo lectura. Las etiquetas locales estaban por detrás de la publicación pública. El flujo descarga todas las etiquetas en el runner. |
| Pruebas del proyecto | 166 pruebas de Rust en el workspace y 2 en native. Las 6 opcionales del workspace permanecieron omitidas. Pasaron Clippy con advertencias como errores en Linux, TypeScript, Vite y el control de CSP. Las pruebas unitarias existentes incluyen dobles y servidores locales. Las [llamadas](INTERRUPCIONES.md) utilizaron servicios reales. |
| Linux, versión local de comprobación 0.1.12 | Se generaron el DEB, el AppImage y el tar de Tauri, el binario y el tar de GPUI. El programa extraído del DEB, el AppImage ejecutado con extracción y el binario GPUI informaron 0.1.12. Se comparó el contenido de cada tar byte por byte contra el ejecutable correspondiente. Sin instalación. |
| Empaquetado de GPUI | Se ejecutaron las dos pruebas en perfil release con destino explícito `x86_64-unknown-linux-gnu`. El identificador de versión fue inyectado en la compilación. |
| Compatibilidad con Tauri 0.1.11 | Los siete archivos públicos de Windows y macOS coincidieron con los SHA-256 publicados. Se validaron las dos aplicaciones en sus tar, el ZIP y la presencia y tamaño no nulo de las demás descargas. Se reconstruyó el ZIP con PowerShell en Linux y el ejecutable publicado mantuvo todos sus bytes. No se ejecutaron estos programas. |
| Publicación incompleta | Se pasó el conjunto parcial real al ensamblador. Se rechazó antes de crear el manifiesto. El conjunto completo de ocho artefactos requiere una ejecución en GitHub. |
| Comprobación cruzada | `cargo check --all-targets` pasó para el workspace nativo con `x86_64-pc-windows-msvc`, `aarch64-apple-darwin` y `x86_64-apple-darwin` desde Linux. Se usaron cabeceras de compilación cruzada y el Metal generado a partir de las fuentes de GPUI. El compilador de shaders de Windows solo se ejecutará en el runner, la comprobación en Linux usó el modo de desarrollo del renderer. |
| Pendiente en los runners | Construcción y ejecución nativas en macOS y Windows, validación de bandeja, micrófono, permisos y descargas en esos sistemas. También queda por ejecutar la matriz completa con los ocho artefactos y verificar una actualización contra el nuevo manifiesto publicado. |

En la primera pasada de Linux falló `linuxdeploy` en el entorno restringido, que tampoco disponía de `patchelf`. Se verificó el AppImage con la herramienta temporal y se volvió a ejecutar la construcción completa del candidato local. La dependencia figura en el trabajo de Tauri para Linux. La prueba de paquetes utilizó una copia privada sin marcas de medición ni credenciales.

## Lista de comprobación y reversión

- [x] Mantener las rutas de Tauri y la actualización nativa de Linux. Comprobar que la compilación GPUI no usa el binario de Tauri.
- [x] Validar el flujo, las pruebas locales y los cinco ficheros de Linux. Revisar el rechazo del conjunto incompleto.
- [ ] Validar una ejecución completa sin publicar en GitHub. Revisar las ocho compilaciones y la coincidencia de las 18 entradas en el inventario y en las sumas. Abrir un paquete de cada cliente en cada plataforma.
- [ ] En la primera publicación autorizada, verificar la descarga de `latest.json`, las sumas, la selección de un cliente en su propio actualizador y el arranque de ambos después de actualizar.

Si la matriz, el inventario o las sumas fallan, el trabajo de publicación queda bloqueado. Si la subida de una versión nueva se interrumpe, conservar el borrador y reintentar la misma revisión. Cuando ya se publicó una versión y se confirma un problema de arranque, mezcla de clientes o integridad, retirar esa versión de la selección de descargas y marcar la última versión íntegra como la más reciente en GitHub. Una reversión del puntero no degrada una instalación ya actualizada. Para esos equipos, reinstalar el paquete anterior del mismo cliente tras verificar su suma o distribuir un parche con número superior. Conservar las carpetas de configuración y los almacenes de credenciales.

No se crearon commits, etiquetas ni publicaciones durante la comprobación local.

## Archivos modificados

Se agrupan los 30 archivos de VEL-7 y VEL-9. Las rutas de cada fila parten de la raíz del repositorio.

| Área | Directorio | Archivos |
| --- | --- | --- |
| Flujo | `.github/workflows/` | [release.yml](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/.github/workflows/release.yml) |
| Paquetes | `scripts/` | [release-assets.py](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/release-assets.py) |
| Interrupciones | `crates/velt-desktop/src/audio/call/` | [dsp.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/dsp.rs), [orchestrator.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/orchestrator.rs), [mod.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/mod.rs), [duplex.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/duplex.rs) |
| Reproducción | `crates/velt-desktop/src/audio/` | [speaker.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/speaker.rs), [state.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/state.rs) |
| Manifiesto | `crates/velt-core/src/update/` | [client.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/update/client.rs), [manifest.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/update/manifest.rs), [mod.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/update/mod.rs) |
| Actualización | `crates/velt-desktop/src/` | [updater.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/updater.rs) |
| Compilación nativa | `native/` | [Cargo.toml](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/Cargo.toml), [Cargo.lock](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/Cargo.lock), [build.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/build.rs) |
| Integración de escritorio | `native/src/` | [engine.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/engine.rs), [instance.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/instance.rs), [main.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/main.rs), [panel.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel.rs), [shortcuts.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/shortcuts.rs), [storage.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/storage.rs), [tray_native.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/tray_native.rs), [window_control.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/window_control.rs) |
| Panel | `native/src/panel/` | [composer.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/composer.rs), [settings/general.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/settings/general.rs) |
| Uso | Raíz | [README.md](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/README.md) |
| Registro | `docs/281226_interfaz_nativa_velt/` | [INTERRUPCIONES.md](INTERRUPCIONES.md), [PUBLICACION.md](PUBLICACION.md), [LIVE3.md](LIVE3.md), [SERVICIOS.md](SERVICIOS.md) |
