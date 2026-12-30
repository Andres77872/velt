# Velt para Linux con GPUI y los servicios de escritorio

> **Registro histórico.** Esta etapa documenta las dos interfaces que se compararon. La [migración a GPUI](MIGRACION_GPUI.md) recoge el estado actual de la aplicación, los instaladores y las verificaciones.

[Publicación de ambos clientes en Linux, macOS y Windows](PUBLICACION.md) · [Interrupciones en llamada](INTERRUPCIONES.md)

Implementación de [VEL-5](https://arz.youtrack.cloud/issue/VEL-5), iniciada el 28 de diciembre de 2026 a partir del [primer prototipo](PROTOTIPO.md). La versión de Tauri sigue disponible. El programa de GPUI usa Rust, GPUI 0.3 y GPUI Kit 1.2 sin WebView.

**En GNOME Wayland, GPUI mostró el editor unos 237 ms antes al arrancar y 25 ms antes al reabrir. Durante la captura local usó aproximadamente la mitad de la memoria y una décima parte del tiempo de CPU de Tauri.** Al recibir el foco inicial Tauri fue más rápido. La latencia de la primera tecla fue equivalente. Los dos clientes se mantienen en paralelo. La [comparación de voz con Fish Audio](VOZ.md) mide el dictado, la lectura y las llamadas con proveedores reales. [Resultados y alcance](#resultados-de-las-versiones-con-servicios-de-escritorio).

## Abrir los dos clientes

El [lanzador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/gpui.sh) selecciona Rust mediante [rust-toolchain.toml](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/rust-toolchain.toml) dentro de `native/`. Tauri conserva las herramientas y dependencias indicadas en el [README](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/README.md#build-from-source). En Ubuntu, estos paquetes complementan el entorno habitual de escritorio.

```sh
sudo apt install build-essential pkg-config cmake libfontconfig-dev libwayland-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libvulkan1 libpulse0
rustup toolchain install 1.101.0 --profile minimal
./scripts/gpui.sh
```

Para usar las mismas compilaciones optimizadas del comparador, abre cada línea en una terminal, desde la raíz del repositorio.

```sh
./target/compare-tauri/release/velt
./native/target/release/velt-gpui
```

Una instancia de Tauri ya abierta puede recibir las órdenes de su propio binario. GPUI tiene su propio [bloqueo y socket de activación](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/instance.rs). El comparador usa sesiones privadas y ejecuta los clientes por turnos para no atribuir al cliente equivocado las páginas compartidas.

| Acción de GPUI | Desde el panel o el escritorio | Argumento del ejecutable |
| --- | --- | --- |
| Abrir el panel | Abrir Velt · GPUI desde la bandeja | Sin argumentos |
| Mantener residente | Ocultar con la cruz o con Esc desde la pantalla principal | `--background` |
| Mostrar u ocultar la entrada rápida | Ctrl + Mayús + F12 | `--show` |
| Iniciar una llamada o volver a ella | Ctrl + Mayús + F11 | `--call` |
| Abrir ajustes | Ctrl + coma | `--settings` |
| Consultar actualizaciones | Configuración → Actualizaciones | `--updates` |
| Detener el micrófono | Menú de la bandeja cuando hay captura | `--stop-mic` |
| Salir | Ctrl + Q o Salir de Velt · GPUI | `--quit` |

En X11 se registran los [atajos](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/shortcuts.rs) con el servidor de ventanas. En Wayland se piden al portal de atajos globales. La autorización y las combinaciones efectivas dependen del escritorio. Si no las concede, se puede asociar un atajo del escritorio a la ruta absoluta del binario con `--show` o `--call`. En GNOME se necesita una extensión compatible con AppIndicator para ver la bandeja. El botón de fijar evita el cierre por pérdida de foco. En X11 también solicita al gestor de ventanas que lo mantenga encima.

## Qué se guarda

La [importación inicial](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/storage.rs) se ejecuta cuando todavía no existe `io.velt.gpui/settings.json`. Lee la configuración, los comandos, los contadores y la biblioteca de habilidades válidas de Tauri. Cada aplicación conserva sus propias combinaciones globales y el estado de actualización de GPUI empieza sin versiones omitidas. Los cambios posteriores son independientes.

| Datos | GPUI | Tauri |
| --- | --- | --- |
| Preferencias, perfiles, audio y comandos | `$XDG_CONFIG_HOME/io.velt.gpui/` | `$XDG_CONFIG_HOME/io.velt.desktop/` |
| Habilidades, referencias y uso de comandos | `$XDG_DATA_HOME/io.velt.gpui/` | `$XDG_DATA_HOME/io.velt.desktop/` |
| Credenciales nuevas en Secret Service | `io.velt.gpui` | `io.velt.desktop` |

Si XDG no define estas rutas se usan `~/.config` y `~/.local/share`. Los archivos contienen referencias de credenciales. El [adaptador del llavero](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/vault.rs) puede leer la entrada original importada. Reemplazar o quitar la clave en GPUI solo escribe o elimina entradas de su propio espacio. Si Tauri revoca la entrada prestada, hay que guardar la clave desde GPUI para volver a usarla. La opción de sesión solo conserva la clave en memoria. Conversación, borrador y adjuntos también pertenecen a la sesión.

La [configuración nativa](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/settings.rs) contiene las siguientes secciones.

- **Conexiones** permite crear perfiles, seleccionar el proveedor y el modelo, consultar el catálogo, probar la ruta, editar capacidades, guardar o retirar la clave y eliminar perfiles.
- **Comandos y habilidades** permiten editar y activar elementos, importar y exportar archivos y elegir referencias para una consulta.
- **Herramientas** permite configurar búsqueda alojada o externa y las claves de Brave, Serper, Exa y Tavily.
- **Voz** gestiona la clave de Fish Audio, dictado, llamadas, salida, catálogo de voces, prueba de sonido y dispositivos.
- **General** guarda tema, idioma, tamaño del texto, fijación, comportamiento al perder foco, lectura, seguimiento, notificaciones y atajos.
- **Actualizaciones** permite cambiar la comprobación automática, buscar una versión, consultar sus notas y omitirla. Las acciones de descarga, instalación y reinicio dependen de la distribución.

## Voz y bandeja

[velt-desktop](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/lib.rs) aloja la captura y la reproducción del sistema, los medidores, el control de eco, la detección de voz, el dictado, la lectura y la llamada. Los proveedores y los formatos de audio siguen en [velt-core](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/mod.rs). El [adaptador de Tauri](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/voice.rs) conserva los eventos y el canal de niveles. El [motor de GPUI](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/engine.rs) conserva la sesión aunque Wayland destruya la superficie y agrupa los avisos de refresco. Un nuevo nivel de audio no requiere copiar la conversación completa.

La [bandeja](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/tray.rs) usa [StatusNotifierItem mediante ksni](https://docs.rs/ksni/0.4.0/ksni/). El menú cambia cuando hay una captura o una actualización pendiente. Las notificaciones opcionales de respuestas ocultas contienen un texto fijo sin la pregunta ni la respuesta.

- En **Voz → Dispositivos de audio**, Probar mic usa captura local. Cambiar de sección, ocultar o salir detiene esa prueba.
- El botón de micrófono inicia el dictado. Hay modos de pulsación, mantener pulsado, híbrido y parada automática. Esc cancela. La transcripción usa Fish Audio. Enviar el resultado automáticamente es opcional.
- **Escuchar** en una respuesta completa inicia la lectura. Se puede pausar, reanudar o detener.
- La llamada permite alternar entre manos libres y pulsar para hablar, silenciar, interrumpir y colgar. Ctrl + J alterna entre la ventana compacta y la transcripción. El cambio conserva la conexión. La preferencia de detener el micrófono al ocultar está activada por defecto.
- GPUI no distingue las dos teclas Control en los eventos de modificadores de Linux. Si antes se usaba Ctrl derecho para dictar, hay que elegir otro atajo, por ejemplo F8, o usar el botón.

## Instalación y actualizaciones

El [instalador opcional](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/install-gpui.sh) coloca el cliente en `~/.local/bin/velt-gpui` y registra `io.velt.gpui.desktop` y su icono en el directorio de datos del usuario. Conserva `~/.local/bin/velt` y las entradas de escritorio de Tauri. Ejecutar `./scripts/install-gpui.sh` compila e instala. `--skip-build` usa la versión ya compilada.

El [servicio compartido](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/updater.rs) comprueba el intervalo de 24 horas al arrancar, tras 15 segundos, y lo vuelve a evaluar cada 6 horas. La consulta manual está disponible en producción. El [flujo de publicación](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/.github/workflows/release.yml) prepara un ejecutable Linux x86-64 llamado `velt_<versión>_linux_amd64_gpui`, lo incluye en las sumas SHA-256 y anuncia el nombre en `gpui_linux_amd64` dentro de `latest.json`.

La aplicación solo ofrece una versión GPUI si el nombre esperado coincide exactamente. Usa el [cliente de actualizaciones](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/update/client.rs) para comprobar el origen y la suma antes de instalar. La sustitución atómica solo está habilitada para el ejecutable regular en la ruta de instalación de GPUI, en Linux x86-64. Una compilación de Cargo se puede actualizar manualmente. El modo de desarrollo mantiene las consultas desactivadas. Reiniciar tras una actualización descarta la conversación y las claves de sesión.

## Reproducir la medición

El [comparador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/compare-linux.py) necesita una conexión seleccionada en Velt. Prepara ambos binarios con el mismo perfil de producción y Rust 1.101.0. `--skip-build` permite repetir las series sin volver a compilar. Las dependencias adicionales de la prueba de GNOME incluyen AppIndicators, PipeWire, WirePlumber con el perfil `policy`, un llavero temporal y las utilidades de PulseAudio. Las órdenes de instalación corresponden a Ubuntu.

```sh
sudo apt install python3-psutil python3-dbus python3-gi dbus-daemon \
  gnome-shell gnome-shell-extension-appindicator gnome-keyring \
  pipewire-bin pipewire-pulse wireplumber pulseaudio-utils espeak-ng \
  gir1.2-gstreamer-1.0 gir1.2-gst-plugins-base-1.0 gstreamer1.0-plugins-base \
  gstreamer1.0-pipewire python3-xlib xvfb xauth mesa-vulkan-drivers
python3 scripts/compare-linux.py --wayland --services --rounds 8 --reopens 8 \
  --output /tmp/velt-servicios.json
python3 scripts/compare-linux.py --wayland --services --frames --skip-build \
  --rounds 8 --reopens 8 --output /tmp/velt-servicios-fotogramas.json
python3 scripts/compare-linux.py --skip-build --rounds 8 --reopens 8 \
  --output /tmp/velt-x11.json
```

- [Los servicios aislados](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/desktop_services.py) arrancan con HOME, XDG, D-Bus, Secret Service, GNOME y PipeWire temporales. La configuración de la prueba conserva los metadatos del perfil seleccionado sin referencia de credencial. La sesión de prueba usa español, tema oscuro y escala 1.
- Se comprueba que el mismo GNOME privado controla la bandeja y los eventos de entrada. Ambos clientes se ejecutan primero en segundo plano hasta verificar que registraron su menú y guardaron la fecha de una consulta real de actualización. La siguiente medición excluye la espera de red gracias al intervalo de comprobación persistido.
- En cada arranque se mide la memoria con el panel abierto, se abre la sección de dispositivos y se pulsa el control de prueba del micrófono. El comparador comprueba el PID del flujo de captura, dirige la misma frase de eSpeak NG en directo a una entrada virtual y mide tres segundos de actividad. Después detiene el micrófono desde la bandeja y verifica el cierre del flujo y la restauración del menú. No accede a un micrófono físico ni envía audio o preguntas a proveedores.
- El tiempo de apertura del micrófono se cuenta desde la liberación del botón hasta que PipeWire publica el flujo del proceso. El tiempo de cierre va desde la orden del menú por D-Bus hasta la desaparición del flujo. Ambas medidas incluyen las consultas a `pactl`, con pausas de 5 ms entre intentos. No indican cuándo llega la primera muestra de sonido ni cuánto tarda una transcripción.
- Después se oculta la ventana y se cronometra la reapertura mediante una segunda invocación con `--show`. El orden de los clientes se alterna entre rondas. El tiempo de arranque incluye crear el proceso con las cachés disponibles. El evento de foco en Wayland puede preceder al dibujo de la interfaz.
- [La medición de fotogramas](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/wayland_frames.py) incluye las animaciones de GNOME y la entrega del fotograma a GStreamer. Detecta el editor, el texto de ayuda y el botón de envío en sus colores finales. Cronometra la desaparición de la ayuda tras escribir una letra, comprueba que Enviar se activa y borra la letra. Xvfb mide el contenido de la ventana por sondeo, con renderizado por software y sin GNOME. Los datos de X11 sirven como control independiente.
- La memoria PSS incluye el proceso principal y sus descendientes, incluidos los procesos WebKit. Excluye servicios externos, compositor y memoria dedicada de vídeo. La CPU suma tiempo de usuario y sistema de los procesos del cliente. El 100 % equivale a un núcleo lógico. Una mediana del 0 % durante dos segundos de reposo no descarta actividad breve.
- Cada JSON incluye tamaños y sumas SHA-256 de los ejecutables, las observaciones por proceso y reapertura, la mediana y el p95. Si los binarios cambian durante la serie, el comparador descarta el resultado.

## Resultados de las versiones con servicios de escritorio

Ubuntu 26.04.1 LTS, Linux 7.0.0-56-generic x86-64, Ryzen 9 9950X3D. GNOME Shell 50.1 con un monitor virtual de 1920 × 1080 a 60 Hz, PipeWire 1.6.2 y WirePlumber 0.5.13. Tauri usó GTK 3.24.52 y WebKitGTK 2.52.6. Ambos clientes de la copia local de Velt 0.1.1 se compilaron con Rust 1.101.0, LTO, optimización por tamaño y una unidad de generación de código.

Cada serie tuvo 8 arranques y 64 reaperturas por cliente. Se calcularon las diferencias respecto de Tauri a partir de las medianas de cada serie. El p95 de las reaperturas corresponde a la observación 61 de 64 al ordenarlas de menor a mayor. Para el arranque y las pruebas de audio hay ocho observaciones por versión, insuficientes para caracterizar valores extremos.

### Wayland con lectura de fotogramas

| Medida | Tauri | GPUI | Cambio de la mediana |
| --- | ---: | ---: | ---: |
| Arranque hasta ver el editor, mediana | 666,29 ms | 429,52 ms | −35,5 % |
| Reapertura hasta ver el editor, mediana | 222,83 ms | 197,88 ms | −11,2 % |
| Reapertura hasta ver el editor, p95 | 225,90 ms | 205,63 ms | — |
| Tecla hasta cambio visible al reabrir, mediana | 32,38 ms | 32,39 ms | ≈ 0 % |
| Tecla hasta cambio visible al reabrir, p95 | 32,87 ms | 33,29 ms | — |

En la primera ronda el editor apareció en 672,8 ms con Tauri y 637,7 ms con GPUI. Se conservaron esas observaciones en la mediana. En el conjunto, GPUI mostró el editor unos 237 ms antes al arrancar y 25 ms antes al reabrirlo. La diferencia de 0,01 ms en la primera tecla queda por debajo de la resolución temporal del monitor y se interpreta como empate.

Los tiempos de foco se pueden adelantar al dibujo. Con lectura de fotogramas, Tauri recibió el foco inicial a los 226,95 ms y GPUI a los 251,66 ms. Al volver a mostrar la barra rápida, las medianas respectivas fueron de 53,95 y 29,22 ms.

### Wayland sin captura de pantalla

| Medida | Tauri | GPUI | Cambio de la mediana |
| --- | ---: | ---: | ---: |
| Arranque hasta recibir el foco, mediana | 215,81 ms | 248,70 ms | +15,2 % |
| Reapertura hasta recibir el foco, mediana | 53,93 ms | 31,35 ms | −41,9 % |
| Reapertura hasta recibir el foco, p95 | 58,01 ms | 35,54 ms | — |
| PSS con el panel abierto, mediana | 258,28 MiB | 133,36 MiB | −48,4 % |
| PSS con la ventana oculta, mediana | 313,05 MiB | 138,36 MiB | −55,8 % |
| CPU con la ventana oculta, mediana | 0,00 % | 0,00 % | — |

La primera medición de memoria con el panel abierto fue de 339,46 MiB en Tauri y 179,40 MiB en GPUI. En las otras siete, los valores oscilaron entre 256,30 y 259,54 MiB en Tauri y entre 133,14 y 133,40 MiB en GPUI. La ventana oculta se midió después de entrar en los ajustes, grabar, cerrar el micrófono y reabrir la barra ocho veces. En este entorno, el proceso residente de Tauri fue acompañado por WebKitNetworkProcess y WebKitWebProcess. GPUI se mantuvo en un proceso.

### Prueba local del micrófono en Wayland

| Medida | Tauri | GPUI | Cambio de la mediana |
| --- | ---: | ---: | ---: |
| Activar el micrófono, mediana | 12,01 ms | 4,46 ms | −62,9 % |
| Detener desde la bandeja, mediana | 10,05 ms | 11,50 ms | +14,4 % |
| PSS durante la captura, mediana | 310,63 MiB | 137,37 MiB | −55,8 % |
| CPU durante la captura, mediana | 16,54 % | 1,66 % | −90,0 % |

En esta serie local se midieron tres segundos en la parte central de una frase larga. Al validar el dictado remoto se detectó y corrigió una pérdida de audio al inicio de la fuente de prueba. Se conserva aquí el registro de la medición local original.

La memoria durante la captura varió de 282,96 a 368,92 MiB en Tauri y de 137,26 a 182,34 MiB en GPUI. El ahorro mediano fue de 173,26 MiB. Los tiempos de CPU incluyen la captura, los eventos y el dibujo del medidor. Las pruebas se hicieron con el mismo motor de audio. La medición no permite atribuir el ahorro a una función concreta del motor gráfico.

La parada por D-Bus difirió en 1,45 ms. Esta diferencia es inferior al intervalo entre sondeos. Con lectura de fotogramas, las medianas de parada fueron de 11,53 ms en Tauri y 11,63 ms en GPUI. Más abajo se describe la comprobación adicional con el [menú visible de GNOME](#tiempo-de-parada-desde-la-bandeja).

### X11 con Xvfb

| Medida | Tauri | GPUI | Cambio de la mediana |
| --- | ---: | ---: | ---: |
| Arranque hasta ver el editor, mediana | 743,34 ms | 175,92 ms | −76,3 % |
| Reapertura hasta ver el editor, mediana | 21,03 ms | 5,27 ms | −74,9 % |
| Reapertura hasta ver el editor, p95 | 45,34 ms | 5,62 ms | — |
| Tecla hasta cambio visible al reabrir, mediana | 25,74 ms | 15,03 ms | −41,6 % |
| Tecla hasta cambio visible al reabrir, p95 | 48,51 ms | 17,18 ms | — |
| PSS con el panel abierto, mediana | 298,25 MiB | 171,61 MiB | −42,5 % |
| PSS con la ventana oculta, mediana | 297,54 MiB | 169,87 MiB | −42,9 % |
| CPU con la ventana oculta, mediana | 0,00 % | 0,00 % | — |

En la primera ronda el editor apareció en 842,1 ms con Tauri y 333,6 ms con GPUI. Xvfb usó Mesa por software. Esta serie no incluye un anfitrión de bandeja ni una prueba de audio. No se debe extrapolar su diferencia de tiempos a un escritorio con aceleración gráfica y compositor.

### Identidad y alcance de las mediciones

En las tres series se verificaron los mismos ejecutables de producción. Los 24 arranques y 192 ciclos de reapertura por cliente se mantuvieron separados por entorno. Se recalcularon las medianas y los percentiles desde las observaciones guardadas. Los tamaños de archivo excluyen las bibliotecas del sistema que carga cada aplicación.

| Ejecutable | Tamaño | Inicio de la suma SHA-256 |
| --- | ---: | --- |
| `target/compare-tauri/release/velt` | 11,83 MiB | `ee3be54ee3d708fa` |
| `native/target/release/velt-gpui` | 29,16 MiB | `769c72e502a9ff19` |

Los ensayos representan el uso local de la interfaz y el audio en este equipo. Quedan fuera la latencia de red, el coste de inferencia, la entrada y salida de audio físicas y el comportamiento en otros equipos. Las cifras del primer prototipo corresponden a una carga distinta. En esta etapa, los dos clientes incorporan los servicios de escritorio y pasaron por los mismos pasos antes de medir la reapertura.

## Validación funcional

Las [pruebas de persistencia de GPUI](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/storage/tests.rs) usan directorios temporales, el formato real de ajustes y la plantilla de habilidad que ofrece Velt. Comprueban que el segundo arranque respeta los cambios de voz, tema, texto, comprobación automática, comandos y habilidades, y que las ediciones locales conservan las originales de Tauri. Se pueden ejecutar por separado.

```sh
(cd native && cargo test --locked)
cargo test --locked --workspace --lib
cargo test --locked -p velt-core --test v1 --test audio
```

Se completaron 155 pruebas distintas. Las bibliotecas y el adaptador de Tauri aportan 131, los conjuntos `v1` y `audio` añaden 22 y el cliente nativo incorpora 2. En las 131 se incluyeron las pruebas que requieren un llavero temporal y dispositivos de audio privados. La orden de bibliotecas sin ese entorno omite las pruebas marcadas como ignoradas. Los [ensayos de voz remota](VOZ.md) se documentan por separado y se excluyen de ese recuento.

Las pruebas unitarias heredadas aíslan algunas dependencias con un llavero en memoria y transportes HTTP y WebSocket simulados. Las verificaciones gráficas y las mediciones usaron las aplicaciones y los servicios reales.

- En **Linux** se abrieron ambos clientes simultáneamente, con un área visible de 704 × 520. El atajo de GPUI volvió a mostrar su barra rápida mientras Tauri seguía abierto. Se inspeccionaron también las vistas de 420 × 350 con y sin perfil. El árbol de dependencias de GPUI y sus bibliotecas enlazadas excluyen Tauri, Wry y WebKit. En Tauri se conservan los 84 comandos registrados y las firmas de los comandos de audio, chat y actualizaciones.
- La prueba de **persistencia** incluyó la creación de perfiles y el guardado de claves desde la interfaz. Secret Service recibió las entradas y el archivo de ajustes solo contenía referencias. Tras importar una conexión de Tauri en GPUI, se pudo comprobar y retirar la clave en GPUI y volver a usarla desde Tauri. Se comprobó también el reinicio con tema claro, texto grande, un comando desactivado y una habilidad creada a partir de la plantilla del producto.
- La **bandeja** se probó con GNOME AppIndicators. Se abrieron y cerraron los dos clientes desde sus menús. Se hizo clic sobre «Detener micrófono» en el menú visible de GPUI y se verificó el cierre de la captura en PipeWire.
- En **voz** se guardaron la entrada y la salida, se reinició el cliente y se comprobó que la captura correspondía a la fuente elegida. Cambiar de dispositivo cerró la prueba. Se comprobó la captura de audio con el botón y con atajos, la cancelación con Esc, la liberación al ocultar el panel y la parada mediante `--stop-mic`. Se repitió el uso de F8 tras guardar y volver a abrir Velt. La prueba de pulsar para hablar incluyó una pulsación corta. Se observó la conexión de la llamada en 704 × 228 y el cambio a la transcripción en 704 × 520 con Ctrl + J.
- **OpenRouter** aceptó la conexión de prueba. **Fish Audio** devolvió HTTP 401 al comprobar la credencial de pruebas y al conectar la llamada. Velt mostró el rechazo y liberó la entrada. En esa primera etapa solo se comprobó la autenticación de la conexión guardada. Con la autorización posterior se completaron los [ensayos de voz de extremo a extremo](VOZ.md) con la clave guardada en Velt. El comparador local de micrófono sigue funcionando sin enviar audio a proveedores.
- Se validó el **fichero de escritorio** con `desktop-file-validate` en un directorio temporal. Se lanzó el cliente instalado y se consultó el manifiesto público. La [versión 0.1.11](https://github.com/Andres77872/velt/releases/tag/v0.1.11) no anuncia un artefacto GPUI. Los dos clientes guardaron sus propias fechas de comprobación automática.
- Para comprobar la **sustitución local** se usaron las instrucciones de empaquetado, sumas y generación de metadatos de la tarea de publicación sobre el ejecutable recién compilado. Una comprobación local invocó el lector del manifiesto, el verificador y la sustitución atómica en un directorio temporal. La función rechazó la ruta de Tauri y dejó su binario idéntico. El ejecutable de GPUI resultante arrancó y comunicó su versión. No se publicó una versión ni se probó una actualización completa descargada desde GitHub.

## Tiempo de parada desde la bandeja

En el primer ensayo sin captura de pantalla, la orden de menú por D-Bus tardó 38,95 ms con GPUI y 11,39 ms con Tauri hasta que desapareció el flujo de entrada. Con captura del escritorio, los valores fueron 39,12 ms y 10,81 ms. La prueba que invoca el menú por D-Bus omite la señal de activación de ventana. La biblioteca [ksni espera por defecto hasta 20 ms](https://docs.rs/ksni/latest/ksni/trait.TrayMethods.html#method.xdg_token_timeout) por esa señal. Las acciones de Velt no la utilizan. Se desactivó la espera antes de los ensayos finales.

Para medir el efecto se conservaron los dos ejecutables GPUI y se alternaron en el orden anterior, nuevo, nuevo, anterior. Se usaron los mismos dispositivos privados y el mismo monitor virtual de GNOME. En cada ejecución se hicieron cuatro paradas desde D-Bus y cuatro con el puntero en el menú de AppIndicators. Hubo ocho observaciones por método y ejecutable. El tiempo de cierre incluye la comprobación de PipeWire.

| Mediana | Antes | Con el ajuste |
| --- | ---: | ---: |
| Respuesta de la llamada de menú por D-Bus | 21,41 ms | 1,34 ms |
| Orden por D-Bus hasta la desaparición de la captura | 32,99 ms | 12,70 ms |
| Clic sobre «Detener micrófono» en GNOME hasta la desaparición de la captura | 30,56 ms | 30,11 ms |

La mejora se observa en la activación directa del menú sin señal adicional. La diferencia con el puntero en el menú visible es inferior al intervalo de sondeo. Se comprobó también que ambos clientes se pueden volver a abrir y cerrar desde sus bandejas.

## Archivos de esta etapa

| Parte | Cambios en el repositorio |
| --- | --- |
| Cliente GPUI | [Manifiesto y dependencias](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/Cargo.toml), [bloqueo](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/Cargo.lock), [compilación](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/build.rs), [inicio](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/main.rs), [motor](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/engine.rs), [instancia](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/instance.rs), [atajos](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/shortcuts.rs), [almacenamiento](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/storage.rs), [bandeja](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/tray.rs) y [pruebas](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/storage/tests.rs). |
| Interfaz | [Panel](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel.rs), [editor](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/composer.rs), [conversación](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/feed.rs), [menús](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/menus.rs), [voz](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/voice.rs), [configuración](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/settings.rs) y sus vistas de [conexiones](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/settings/connections.rs), [biblioteca](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/settings/library.rs), [audio](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/settings/audio.rs) y [preferencias y actualizaciones](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/settings/general.rs). |
| Código común | [Cargo.toml](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/Cargo.toml) y [Cargo.lock](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/Cargo.lock) incorporan [velt-desktop](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/Cargo.toml). Los módulos `src-tauri/src/audio/`, `audio_io/` y `vault.rs` pasaron a [crates/velt-desktop/src/](https://github.com/Andres77872/velt/tree/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/), junto con la lógica de atajos de portal y del actualizador. En [velt-core/src/update/](https://github.com/Andres77872/velt/tree/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/update/) cambiaron `mod.rs`, `manifest.rs`, `client.rs` e `install.rs`. |
| Tauri | [Dependencias](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/Cargo.toml) y adaptadores en [src-tauri/src/](https://github.com/Andres77872/velt/tree/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/) para `lib.rs`, `state.rs`, `tray.rs`, `voice.rs`, `commands/{mod,audio,chat,updates}.rs`, `desktop/{mod,portal}.rs` y `updater/{mod,detect}.rs`. La interfaz de TypeScript y CSS se conserva. |
| Ejecución y entregas | [Comparador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/compare-linux.py), [servicios de prueba](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/desktop_services.py), [instalador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/install-gpui.sh), [publicación](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/.github/workflows/release.yml), [comprobaciones de shell](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/check.sh) y [PowerShell](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/check.ps1). |
| Documentación | [README](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/README.md), [viabilidad](VIABILIDAD.md), [prototipo](PROTOTIPO.md) y este registro. |
