# Velt con GPUI y GPUI Kit

[VEL-10](https://arz.youtrack.cloud/issue/VEL-10) · 29 de diciembre de 2026 · [Archivos modificados](ARCHIVOS_GPUI.md) · [Guía de publicación](../wiki/architecture/updates-and-releases.md)

**Una sola interfaz de escritorio.** Las cuatro compilaciones parten de la aplicación Rust [`velt`](../../native/Cargo.toml). Se conservan las descargas `_gpui` para que los usuarios del prototipo puedan actualizar sin mover sus datos. El producto principal y esas descargas utilizan el mismo código y el mismo motor gráfico. Windows también compila la variante portátil.

El punto de partida fue [`30d5b62`](https://github.com/Andres77872/velt/commit/30d5b6299f9138f99f81f24848cbe749ae6a5667). El [run 52628895732](https://github.com/Andres77872/velt/actions/runs/52628895732) corresponde al flujo anterior de [v0.1.12](https://github.com/Andres77872/velt/releases/tag/v0.1.12). El nuevo flujo [se detuvo al preparar los paquetes de macOS para v0.1.13](#empaquetado-de-macos-en-la-ejecución-52653168940).

## Qué cambia para quien ya usa Velt

| Instalación | Selección y datos |
| --- | --- |
| Velt normal | `velt`, `velt.exe` y `Velt.app` conservan `io.velt.desktop`. El usuario sustituye el programa y abre Velt con la configuración existente. |
| Prototipo GPUI | `velt-gpui`, `velt-gpui.exe`, las descargas directas `velt_*_gpui` y `velt_*_gpui.exe` y `Velt GPUI.app` conservan `io.velt.gpui`. El nombre del ejecutable determina el perfil. |
| Portátil | `--portable`, el archivo vecino `velt.portable` o el ejecutable portátil dedicado usan `velt-data` junto al programa. En AppImage se utiliza la carpeta de la imagen. El EXE portátil conserva su modo aunque cambie de nombre. |
| Windows ZIP | La extracción normal mantiene el perfil del usuario. Solo la activación explícita del modo portátil cambia la ubicación de los datos. El actualizador distingue el ZIP, el EXE portátil, la instalación rápida y NSIS. |

Los archivos `settings.json`, `commands.json`, `command_usage.json` y la carpeta `skills` se abren en sus ubicaciones anteriores. Los secretos siguen en el almacén del sistema o en memoria para la sesión. [Storage](../../native/src/storage.rs) mantiene las referencias existentes. Al crear por primera vez el perfil de compatibilidad se copian las preferencias y bibliotecas, se restablecen sus atajos de inicio y su estado de actualización y se conservan las referencias de lectura. Las credenciales nuevas o reemplazadas quedan en el espacio de ese perfil.

Hay que cerrar la instancia anterior antes de sustituir el ejecutable. Las conversaciones y las claves temporales terminan al salir. Conviene exportar los intercambios que se quieran conservar. Los [directorios por sistema](../../README.md#7-language-session--local-data) y [atajos](../../README.md#2-everyday-shortcuts--controls) se detallan en la guía de usuario.

## Implementación

- [Workspace](../../Cargo.toml) con una sola resolución de dependencias y [Rust 1.101.0](../../rust-toolchain.toml). [GPUI Kit 1.2.0](https://gpui-kit.com/docs/installation/) integra GPUI 0.3 y los controles de escritorio. El panel reutiliza la paleta, los iconos y las fuentes Geist y Geist Mono. Se retiraron el host de Tauri, los permisos de su WebView, la interfaz TypeScript, Vite y los manifiestos de Node.
- [Núcleo](../../crates/velt-core/src/) para configuración, ejecución de consultas, proveedores, búsqueda, citas, adjuntos, comandos, habilidades y formatos persistidos. [Servicios de escritorio](../../crates/velt-desktop/src/) para captura, reproducción, llamadas, acceso al llavero y actualización. [Engine](../../native/src/engine.rs) vive mientras la aplicación está abierta, incluso si Wayland destruye la superficie.
- [Panel](../../native/src/panel.rs) con entrada compacta, editor, conversación, lectura, estados del agente, seguimiento de respuestas, copia de código, recuperación de errores, confirmación de regeneración, edición, conversación anterior y vista previa de exportación Markdown. La [guía de interfaz](../wiki/architecture/frontend-and-ux.md) describe los componentes y límites.
- Se recuperaron los menús `#`, `/` y `@`, las acciones rápidas, los indicadores de perfil y búsqueda del comando activo, la prueba de atajos, el editor de habilidades y la revisión de cambios sin guardar. El tema del sistema sigue los eventos de apariencia. El zoom por sesión y el tamaño de letra guardado se ajustan por separado.
- El [portapapeles](../../native/src/clipboard.rs) consulta tipos disponibles mediante X11 o XWayland, Win32 o AppKit. En Wayland puro GPUI conserva la selección y hay una acción manual de pegado. No se transfiere contenido sin una acción del usuario. En Wayland, fijar el panel evita su cierre por pérdida de foco y el compositor decide el orden de las ventanas.
- [Identidad](../../native/src/identity.rs), [activación](../../native/src/instance.rs), [atajos](../../native/src/shortcuts.rs), bandeja y notificaciones utilizan los servicios del escritorio. Se aceptan `--show`, `--call`, `--settings`, `--updates`, `--background`, `--stop-mic` y `--quit`. Los accesos principales son `Ctrl+Shift+Espacio` y `Ctrl+Alt+Espacio`. La descarga de compatibilidad inicia con `Ctrl+Shift+F12` y `Ctrl+Shift+F11`.
- El motor por defecto sigue la cascada Fish Audio → modelo de la conexión → Fish Audio. Live 3 sigue siendo una opción experimental. Continúan el dictado, la lectura, el catálogo de voces, las pruebas de dispositivos, el modo manos libres, pulsar para hablar, la interrupción, el silencio y la transcripción de la llamada.

## Compilaciones, paquetes y actualizaciones

| Destino | Paquetes principales | Compatibilidad | Validación local |
| --- | --- | --- | --- |
| Linux x86-64 | DEB, AppImage y tar.gz | ELF y tar.gz | Compilación release, empaquetado, apertura y cierre. RPM local opcional. |
| Windows x64 MSVC | NSIS, ZIP y EXE portátil | EXE y ZIP | Comprobación cruzada de Rust, recursos PE, scripts PowerShell y prueba del empaquetador con el GPUI previo. |
| macOS Apple Silicon | DMG y tar.gz con `Velt.app` | DMG y tar.gz con `Velt GPUI.app` | Comprobación cruzada de Rust para aarch64 y revisión del formato de paquetes previos. |
| macOS Intel | DMG y tar.gz con `Velt.app` | DMG y tar.gz con `Velt GPUI.app` | Comprobación cruzada de Rust para x86-64 y revisión del formato de paquetes previos. |

El [workflow](../../.github/workflows/release.yml) prepara la versión, construye en cuatro runners nativos de GitHub, verifica el catálogo y solo entonces permite publicar desde `master`. Las solicitudes de incorporación a `master` y los despachos con `dry_run` terminan en la verificación. Se conservan 18 descargas, `latest.json` y `velt_<versión>_checksums.txt`. Los instaladores rápidos [Unix](../../scripts/install.sh) y [Windows](../../scripts/install.ps1) conservan los nombres, ubicaciones de instalación y mecanismos de verificación. La versión local por defecto es `0.1.1`, heredada de Cargo. En las publicaciones, la etiqueta de Git determina `VELT_VERSION`.

[El manifiesto](../../scripts/release-assets.py) usa `assets.velt` para los paquetes principales. El actualizador nativo exige la coincidencia de plataforma y nombre y no ofrece un paquete web antiguo. Se conservan `assets.gpui` y `gpui_linux_amd64` para descargas anteriores. Las AppImage escribibles y las instalaciones rápidas compatibles de Linux pueden reemplazarse tras verificar SHA-256. DEB, Windows y macOS conservan la actualización guiada.

[El control de dependencias](../../scripts/verify-native.py) consulta Cargo para cada destino, con las dependencias de compilación y todas las características de Cargo. No encontró Tauri, Wry, WebKitGTK ni WebView2 en los cuatro árboles efectivos. El lockfile todavía registra `tauri-winrt-notification` como dependencia de Windows de `notify-rust`. Esta última se usa en Linux y su backend de Windows no se compila en los destinos de Velt. El cliente para Windows usa WinRT directamente.

## Verificación

- En Linux, `./scripts/check.sh` completó 167 pruebas del workspace y repitió 10 con la función `portable`. Seis pruebas optativas quedaron fuera de la ejecución ordinaria. Las pruebas unitarias existentes de transporte usan servidores locales. Los recorridos con aplicación y proveedores reales se realizaron aparte. Pasaron Rustfmt, Clippy con avisos tratados como errores, la comprobación de dependencias de los cuatro destinos con y sin la característica `portable`, `actionlint`, ShellCheck y el análisis de los scripts de PowerShell.
- Se guardó con el ejecutable Tauri anterior un perfil temporal de OpenAI con `gpt-4o` sin clave. Se activó el tema oscuro, se cambió el idioma a español, se deshabilitó `#toes`, se guardó la habilidad `release-notes` y se desactivó la comprobación automática. Se salió desde Configuración y se abrió el nuevo binario estándar en el mismo directorio. El panel GPUI mostró esos valores. Se compararon `settings.json`, `commands.json` y `SKILL.md` antes y después, con coincidencia byte por byte.
- Se abrieron simultáneamente los perfiles estándar, de compatibilidad y portátil en GNOME Wayland privado. Se guardó español en el estándar e inglés en el alternativo. Tras reiniciar persistieron los dos idiomas y sus atajos diferenciados. `--portable --quit` cerró solo la instancia portátil. También se comprobó el marcador `velt.portable`, la ruta física de AppImage y el instalador local de compatibilidad.
- Se probaron la bandeja, la consulta pública de actualización, la reapertura desde notificación, el token de activación, el dictado con teclado, la distinción entre Control izquierdo y derecho, F1, zoom, menús, deshacer cambios de formulario, edición de `SKILL.md`, cambio de tema y conservación del borrador al retirar un comando. En Wayland con y sin XWayland se observaron cero transferencias de la captura antes del clic y una después. Se pegó texto que superaba 16 000 caracteres como adjunto.
- Con un perfil temporal sin clave, se adjuntó una imagen y se confirmó la activación de entrada visual. Se verificó en disco el cambio de la capacidad y en el panel el reintento con el adjunto hasta el aviso de clave requerida. La imagen de esa prueba no se envió a un proveedor.
- Se probaron la verificación de suma y la función de instalación Linux de `install.sh` con el tar de esta compilación y HOME temporal. Se comprobaron el ejecutable, los iconos, el archivo de escritorio y el registro de versión. Un ejecutable temporal vinculado con la biblioteca real `velt-core` ejercitó la sustitución local de los tres destinos con los archivos recién empaquetados, sin descargar una versión futura ni simular respuestas. Tras cada sustitución se verificaron los bytes y la salida de `--version`. La detección y descarga de la futura publicación todavía no se han podido probar de extremo a extremo.
- La comprobación de compatibilidad utilizó los archivos reales de `v0.1.12`. El nuevo ensamblador validó los 18 archivos y reprodujo sus nombres y sumas sin alterarlos. Para validar NSIS y el ZIP de PowerShell se usó el ejecutable GPUI x64 de esa publicación. La extracción de ambos produjo el mismo EXE de entrada. No se distribuyen estos archivos de prueba.
- La comprobación cruzada usó `cargo check` desde Linux, con las bibliotecas de destino de Rust, LLVM y cabeceras de compatibilidad. Para macOS se prepararon las fuentes de shaders del paquete GPUI. No se realizó el enlazado final para macOS o Windows ni se ejecutaron esas aplicaciones en Linux. Las pruebas nativas pendientes se detallan al final.

### Chat y voz con proveedores reales

Se utilizó una sesión GNOME Wayland con HOME y D-Bus independientes, PipeWire y dispositivos virtuales. El audio de entrada fue una frase de prueba sintetizada localmente. Se usaron Fish Audio y [OpenRouter Free](https://openrouter.ai/openrouter/free) reales. Se verificaron una respuesta, edición, regeneración y la escritura de la exportación Markdown mediante el diálogo de guardado del sistema. La notificación de respuesta del panel oculto permitió volver a la conversación.

La credencial de Fish del entorno de pruebas respondió HTTP 401. Se utilizó la referencia guardada en Velt mediante acceso de solo lectura al secreto ya desbloqueado, sin solicitar desbloqueos. Se verificó que el archivo de preferencias personal permaneció intacto. No se registraron claves ni se usó el micrófono físico.

Se comprobó el dictado en español, la reproducción de una respuesta y una llamada con el motor de cascada. El panel mostró la respuesta «verde». En otra llamada con audio en curso se interrumpió con `Ctrl+.`. La última actividad de voz en la salida virtual se observó **29 ms** después del atajo. Se monitorizó PCM mono a 24 kHz en bloques de 10 ms con umbral de −46 dBFS. La captura y la reproducción permanecieron conectadas, se probó silencio y reactivación y se confirmó el cierre de ambos flujos al colgar.

En esa muestra transcurrieron **3 525 ms** entre el final de la reproducción de entrada y el primer bloque de voz de respuesta. Es una observación del recorrido completo, incluido el proveedor, distinta del tiempo de interrupción. No permite atribuir una mejora de latencia de red al cambio de interfaz. Live 3 conserva su implementación y sus [mediciones anteriores](LIVE3.md). No se repitió la prueba de pago de Live 3 durante esta migración.

## Rendimiento observado en Linux

En el mismo Ubuntu 26.04.1 con GNOME 50.1, Wayland y PipeWire privados se compararon el ejecutable Tauri anterior y la compilación final de GPUI. Se alternó el orden de los clientes, con cinco arranques de proceso y 25 reaperturas por cliente. El inicio de proceso no supone una caché de disco vacía. Ambos usaron el mismo diseño de prueba, idioma y perfil sin credenciales. Esta serie se realizó sin la carga opcional de servicios de escritorio.

| Medición | Tauri, mediana | GPUI, mediana | Diferencia | Tauri / GPUI, p95 |
| --- | ---: | ---: | ---: | ---: |
| Primer cuadro | 676,87 ms | 416,33 ms | −38,5 % | 845,23 / 630,60 ms |
| Primer foco de teclado | 210,73 ms | 248,01 ms | +17,7 % | 263,87 / 462,38 ms |
| Reapertura visible | 226,45 ms | 189,50 ms | −16,3 % | 251,25 / 196,48 ms |
| Foco al reabrir | 58,19 ms | 23,20 ms | −60,1 % | 83,49 / 29,56 ms |
| Tecla hasta cambio visible | 32,37 ms | 32,03 ms | −1,1 % | 33,14 / 32,57 ms |
| Memoria proporcional con el panel abierto | 215,77 MiB | 87,00 MiB | −59,7 % | 295,27 / 110,32 MiB |
| Memoria proporcional oculto | 214,25 MiB | 87,74 MiB | −59,0 % | 295,13 / 110,45 MiB |
| CPU en reposo oculto | 0,00 % | 0,00 % | Sin cambio medible | 0,00 / 0,00 % |

La memoria indicada es PSS, que reparte las páginas compartidas entre los procesos. En esta máquina el panel apareció antes, consumió menos memoria y recuperó el foco antes al reabrirlo. **El primer foco tardó 37,28 ms más**. El coste del cambio en pantalla al escribir fue muy parecido. El binario sin comprimir creció de 12 607 080 a 31 023 296 bytes. El p95 de cinco observaciones es el máximo de la serie. Ninguno de estos datos mide la velocidad de Fish ni del modelo.

En una segunda serie de GPUI con la bandeja, la consulta real de actualización y el medidor de micrófono sobre dispositivos virtuales, las medianas fueron 414,45 ms hasta el primer cuadro, 194,70 ms para reabrir, 25,24 ms para recuperar el foco y 86,79 MiB de PSS visible. La captura tardó 5,29 ms en abrirse y 5,69 ms en cerrarse. Se usaron tres arranques y nueve reaperturas.

Por separado se verificó X11 en Xvfb con renderizado por software. La entrada de teclado y dos reaperturas funcionaron. No se mezclaron esas observaciones con los tiempos de Wayland.

### Reproducción

[compare-linux.py](../../scripts/compare-linux.py) acepta un ejecutable anterior sin incluirlo en las compilaciones del producto. Requiere una conexión local configurada para medir el lanzador. La copia temporal omite la referencia a la credencial.

```sh
cargo build --release --locked -p velt
python3 scripts/compare-linux.py --skip-build --rounds 5 --reopens 5 --wayland --frames --baseline /ruta/al/velt/anterior
python3 scripts/compare-linux.py --skip-build --rounds 3 --reopens 3 --wayland --frames --services
```

| Ejecutable medido | SHA-256 |
| --- | --- |
| GPUI en Ubuntu 26.04 | `564518158bd22a6c3789142493c42f08dacf89737decb5d26cfd499834424652` |
| Tauri anterior de referencia | `bd824d23831935582cc9a8fafeb8e1d5f46a85ea034cb031ef13bb3dec694c8c` |

### Paquetes locales

**Para probar la migración en Linux se recomiendan los archivos de `target/release/ubuntu-22.04/`.** Se compilaron desde una copia limpia de los 164 archivos utilizados por el proyecto y se comparó esa copia con el checkout. El contenedor local usó Ubuntu 22.04.5, Rust 1.101.0, glibc 2.35 y un caché verificado de dependencias públicas, sin red durante la compilación ni acceso al perfil personal. Se ejecutaron el control de dependencias, Rustfmt, Clippy, las 167 pruebas, la compilación optimizada, el empaquetador y el paso de Linux del workflow. El contenedor usó su Python 3.10 para el paso de empaquetado con versión explícita. GitHub configura Python 3.13.

En la primera ejecución del empaquetador se generó el DEB y `appimagetool` se detuvo por falta de la utilidad `file`. Se añadió el paquete a las dependencias de Ubuntu en el workflow y la guía. Al ejecutar de nuevo se generaron el DEB, la AppImage, el tar normal, el ejecutable de compatibilidad y su tar. Se verificó el símbolo de glibc de versión más alta, `GLIBC_2.35`. El SHA-256 del ejecutable es `57cf71d322dd1f0d73f43dd73a87957d7da0b9d29faf828b76e5020d5cfba562`.

Con ambas compilaciones de Linux se extrajeron el DEB y el tar y se inició la AppImage mediante `--appimage-extract-and-run`. Los tres paquetes de cada grupo mostraron el mismo panel, recibieron el foco y respondieron a `--quit` en el compositor GNOME privado de la máquina de desarrollo. La prueba del DEB cubrió su contenido y su ejecutable sin instalar paquetes en el sistema anfitrión.

```sh
(cd target/release/ubuntu-22.04 && sha256sum -c SHA256SUMS)
```

La compilación de la máquina de desarrollo utiliza símbolos de glibc 2.43. Los paquetes locales de esa compilación se encuentran en `target/release/native-linux/` y el RPM opcional en `target/release/bundle/rpm/`. El comando siguiente comprueba los seis archivos desde la raíz del repositorio.

```sh
(cd target/release && sha256sum -c velt_0.1.1_linux_amd64_checksums.txt)
```

## Empaquetado de macOS en la ejecución 52653168940

El [push de `a75f756`](https://github.com/Andres77872/velt/actions/runs/52653168940) del 30 de diciembre de 2026 UTC inició la publicación de v0.1.13. Según la [guía de publicación](../wiki/architecture/updates-and-releases.md), cada arquitectura de macOS debe generar dos DMG y dos archivos tar.gz. [Apple Silicon](https://github.com/Andres77872/velt/actions/runs/52653168940/job/162943228019) e [Intel](https://github.com/Andres77872/velt/actions/runs/52653168940/job/162943228021) superaron 165 pruebas cada una, con cinco omitidas, y terminaron la compilación optimizada. En ambos casos, el paso 11 terminó con `args[@]: unbound variable` antes de ejecutar el empaquetador de Python. [Linux](https://github.com/Andres77872/velt/actions/runs/52653168940/job/162943228013) y [Windows](https://github.com/Andres77872/velt/actions/runs/52653168940/job/162943227966) subieron sus artefactos. GitHub omitió `verify` y `publish`.

El [bloque introducido en `0c00c26`](https://github.com/Andres77872/velt/blob/0c00c268dce7b4e413a68c3dade3c4f6f0a4f3a9/.github/workflows/release.yml#L211-L220) activa `set -u` y deja `args=()` vacío salvo en Windows, donde añade `--portable`. El `/bin/bash` de ambos Mac abortó al expandir `"${args[@]}"`. [Bash 4.4 cambió el tratamiento de los arrays vacíos con `nounset`](https://tiswww.case.edu/php/chet/bash/CHANGES).

El [paso corregido](../../.github/workflows/release.yml#L208-L221) mueve la opción obligatoria `--version "$VELT_VERSION"` al array `args` para que siempre tenga contenido. Mantiene `set -u` y reserva `--portable` para Windows.

### Revisión de compatibilidad

- **Bash y configuración.** En Linux se extrajeron del YAML los cuatro bloques que ejecutan los Mac. Pasaron el análisis de sintaxis con Bash 3.2.57 y 5.3.9. Al aislar la expansión de los argumentos del empaquetador, Bash 3.2.57 reprodujo el error original. Con la corrección ambos intérpretes pasaron la versión una sola vez y seleccionaron los argumentos previstos para los cuatro destinos. También pasaron `actionlint` con ShellCheck y `scripts/verify-native.py`.
- **Paquetes reales.** Con Bash 3.2.57, Python 3.13 y el ejecutable local Linux 0.1.1 se generaron los cinco paquetes de Linux y pasaron las comprobaciones de instalación del workflow. El verificador actual ensambló por separado las 18 descargas oficiales de [v0.1.12](https://github.com/Andres77872/velt/releases/tag/v0.1.12) y reprodujo el archivo de sumas SHA-256 original.
- **macOS.** Las [dos etiquetas de GitHub](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) coinciden con sus arquitecturas. La ejecución anterior firmó y empaquetó GPUI en las mismas imágenes para [Apple Silicon](https://github.com/Andres77872/velt/actions/runs/52628895732/job/162862528564) e [Intel](https://github.com/Andres77872/velt/actions/runs/52628895732/job/162862528843). Con 7-Zip se inspeccionaron los cuatro DMG de v0.1.12 y se comprobó el enlace a `/Applications`. Cada ejecutable Mach-O y su `Info.plist` coincidieron con el tar correspondiente. Bash 3.2 encontró las dos aplicaciones en los tar extraídos, incluido el nombre `Velt GPUI.app` con espacio. Se revisaron las opciones de [montaje y desmontaje](https://manp.gs/mac/1/hdiutil), [verificación de firma](https://manp.gs/mac/1/codesign) y [lectura de metadatos](https://manp.gs/mac/8/PlistBuddy).

Falta ejecutar en ambos Mac la revisión corregida para comprobar la firma, el montaje y la ejecución de los paquetes nuevos. La opción `dry_run` permite hacerlo sin publicar. [Reintentar la ejecución fallida conserva la revisión original](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/re-run-workflows-and-jobs).

## Verificación antes de publicar

1. Ejecutar el workflow sobre la revisión propuesta mediante PR o `dry_run`. Revisar los cuatro artefactos y `verified-release`. El control de la rama y las etiquetas queda en manos del mantenedor.
2. En Windows comprobar instalación y desinstalación silenciosas de NSIS, versiones PE, acceso directo, contenido del ZIP normal y de compatibilidad y almacenamiento tras renombrar el portátil. Verificar en un escritorio real el atajo, la bandeja, el audio y las credenciales. El paquete conserva distribución sin firma Authenticode.
3. En ambos Mac comprobar arquitectura, firma ad hoc, permisos de micrófono, identificadores de aplicación y montaje de ambos DMG. Probar activación, llavero y audio en escritorio. Se mantiene macOS 13 como mínimo y no se incorpora notarización.
4. En la primera versión publicada comprobar la actualización desde una instalación anterior y revisar las rutas de actualización de Windows. Conservar el paquete anterior para una reversión manual. La [guía de reversión](../wiki/architecture/updates-and-releases.md#rollback) describe el procedimiento.

### Historial relacionado

[Viabilidad](VIABILIDAD.md) · [Prototipo](PROTOTIPO.md) · [Servicios](SERVICIOS.md) · [Voz](VOZ.md) · [Optimización de llamadas](OPTIMIZACION_LLAMADAS.md) · [Interrupciones](INTERRUPCIONES.md) · [Live 3](LIVE3.md) · [Publicación en paralelo](PUBLICACION.md)
