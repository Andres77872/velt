# Velt nativo en Linux · primera fase

> **Registro histórico.** Esta etapa documenta las dos interfaces que se compararon. La [migración a GPUI](MIGRACION_GPUI.md) recoge el estado actual de la aplicación, los instaladores y las verificaciones.

> Registro histórico del primer prototipo. La [guía de la versión con servicios de escritorio](SERVICIOS.md) describe el comportamiento actual, la persistencia y las mediciones con audio activo.

Prueba de [VEL-4](https://arz.youtrack.cloud/issue/VEL-4) sobre la base `7316059`, 28 de diciembre de 2026. La [evaluación previa](VIABILIDAD.md) motivó la comparación.

**Mantendría las dos versiones en paralelo.** En GNOME Wayland, GPUI consumió alrededor de la mitad de la memoria de Tauri y mostró la barra rápida unos 33 ms antes. Tras la apertura, la primera tecla se reflejó en pantalla en unos 32 ms con ambas versiones. El ahorro de memoria es el motivo más claro para seguir probando esta alternativa.

## Probar las dos versiones

Desde la raíz del repositorio se puede abrir Tauri con `./scripts/dev.sh` y GPUI con `./scripts/gpui.sh`. Estos comandos sirven para probar las funciones. Para comparar directamente las dos versiones optimizadas, una vez ejecutado el comparador, se pueden abrir en dos terminales de la misma sesión gráfica.

```sh
./target/compare-tauri/release/velt
./native/target/release/velt-gpui
```

Cada cliente tiene su propia instancia residente. Si Tauri ya está activo, una nueva invocación de Tauri puede dirigirse a ese proceso. El comparador crea sesiones privadas para evitarlo.

El [lanzador de GPUI](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/gpui.sh) entra en [native/](https://github.com/Andres77872/velt/tree/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/), donde rustup selecciona Rust 1.101.0 sin cambiar la herramienta predeterminada de Tauri. El primer arranque compila el binario. Para una compilación de desarrollo más rápida durante las iteraciones se puede usar `cd native && cargo run --locked`. En Ubuntu se necesita el entorno de compilación de Rust y las bibliotecas de escritorio. Esta es una base para el prototipo.

```sh
sudo apt install build-essential pkg-config cmake libfontconfig-dev libwayland-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libvulkan1
rustup toolchain install 1.101.0 --profile minimal
./scripts/gpui.sh
```

El equipo debe disponer de un controlador gráfico compatible. El [backend de GPUI para Linux](https://gpui.rs/docs/platforms/linux/) admite Wayland y X11. Se conserva la [compilación habitual de Tauri](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/README.md#build-from-source), con sus requisitos de Node y WebKitGTK.

| Acción | GPUI |
| --- | --- |
| Abrir el panel completo o volver a él | `./native/target/release/velt-gpui` |
| Iniciar oculto | `./native/target/release/velt-gpui --background` |
| Alternar la entrada rápida | `./native/target/release/velt-gpui --show`. En X11 también `Ctrl+Mayús+F12`. En Wayland se puede asignar la ruta absoluta del binario con `--show` a un atajo del escritorio. |
| Expandir, ocultar o salir | `Ctrl+J`, `Esc` y `Ctrl+Q`. Para salir desde otra terminal se puede usar `./native/target/release/velt-gpui --quit`. |
| Escribir | Intro envía, Mayús+Intro inserta una línea y `Ctrl+.` detiene la respuesta. `#` muestra comandos, `/` y `@` muestran habilidades. |
| Adjuntar | Pegar con `Ctrl+V`, seleccionar con `Ctrl+O` o arrastrar archivos. Pulsar el nombre de una captura abre la vista previa. |
| Leer | `F6` alterna la lectura y el borrador. `Ctrl+Mayús+C` copia la última respuesta completa. `Ctrl+N` crea un chat y la flecha de retorno recupera el anterior. |
| Ajustar la sesión | `Ctrl+,` abre el idioma, el tema y la conexión temporal de OpenRouter. |

## Qué comparten y qué queda aislado

- El [ejecutable](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/main.rs) usa GPUI 0.3.0 a través de GPUI Kit 1.2.0. La resolución de dependencias y el archivo de bloqueo son independientes. El [motor](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/engine.rs) crea un `Assistant` de [velt-core](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/mod.rs). Al llegar eventos, la interfaz agrupa los avisos y consulta el estado del núcleo. Los trabajos de proveedor y de preparación de archivos corren fuera del hilo gráfico.
- Al arrancar, el prototipo copia la configuración y el uso de comandos a una carpeta temporal privada. Lee los comandos y las habilidades existentes. Las credenciales guardadas se consultan mediante el mismo [adaptador de Secret Service](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/vault.rs) con una interfaz de solo lectura. Una clave que solo vive en la memoria del proceso Tauri no se transfiere. Los cambios realizados en GPUI duran hasta salir de ese proceso. Cada aplicación conserva su propia conversación.
- La [ventana](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel.rs) y el [editor](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/composer.rs) siguen el [diseño de Velt](../design-system/README.md). Las fuentes de [native/fonts/](https://github.com/Andres77872/velt/tree/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/fonts/) son instancias estáticas de los WOFF2 existentes, preparadas con FontTools. Geist usa pesos 400, 500 y 600, y Geist Mono, 500. Se conserva la [licencia OFL](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/assets/fonts/OFL.txt). Los iconos Lucide proceden de GPUI Kit.
- El [visor de respuestas](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/feed.rs) usa Markdown seleccionable. Desactiva el HTML, la carga de imágenes del documento y la apertura directa de enlaces del modelo. Las fuentes se abren mediante los identificadores y las URL validadas por el núcleo.
- En [X11](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/x11.rs) se conserva la ventana al ocultarla. En Wayland se libera la superficie y se vuelve a crear con la misma sesión. El tamaño visible excluye la sombra del marco. El botón de fijar evita el cierre al perder el foco. En X11 también solicita mantener la ventana encima a través del gestor de ventanas.

## Comparación reproducible

El [comparador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/compare-linux.py) requiere una conexión seleccionada en Velt para que se active la barra rápida. Ejecuta la interfaz completa sin enviar preguntas. Usa un perfil procedente de la configuración real sin la referencia de credencial, idioma español, tema oscuro, escala 1 y comprobaciones de actualización desactivadas. Los directorios XDG, el bus D-Bus y la pantalla se aíslan de la sesión personal. La configuración de la comparación se descarta al terminar.

```sh
sudo apt install python3-psutil python3-dbus python3-xlib dbus-daemon xvfb xauth mesa-vulkan-drivers
python3 scripts/compare-linux.py --rounds 8 --reopens 8 --output /tmp/velt-x11.json
python3 scripts/compare-linux.py --wayland --skip-build --rounds 8 --reopens 8 --output /tmp/velt-wayland.json
```

La segunda orden requiere GNOME Shell con soporte para monitor virtual. `--skip-build` reutiliza las compilaciones de la primera orden. Si cambia el código, conviene volver a compilar. El comparador usa la misma versión de Rust y el mismo perfil de producción para ambos binarios. El de Tauri queda en `target/compare-tauri/release/velt`. El de GPUI queda en `native/target/release/velt-gpui`.

Para medir también el dibujo en Wayland, se puede ejecutar una tercera serie con la [lectura de fotogramas](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/wayland_frames.py). Usa la interfaz de captura de Mutter y requiere WirePlumber con el perfil `policy`.

```sh
sudo apt install pipewire-bin wireplumber python3-gi gir1.2-gstreamer-1.0 \
  gir1.2-gst-plugins-base-1.0 gstreamer1.0-plugins-base gstreamer1.0-pipewire
python3 scripts/compare-linux.py --wayland --frames --skip-build --rounds 8 --reopens 8 \
  --output /tmp/velt-wayland-frames.json
```

- En X11, Xvfb usa renderizado por software. La medición termina al aparecer el texto de ayuda y el botón de envío. Como Xvfb carece de gestor de ventanas, el comparador da foco X11 al cliente. Inyecta una tecla con XTest, cronometra la desaparición del texto de ayuda y verifica después la activación de Enviar. Borra la letra y comprueba que el editor vuelve al estado inicial. El sondeo espera 2 ms entre lecturas.
- En Wayland, un GNOME Shell privado usa el controlador del sistema. El comparador comprueba que el servicio que recibe las teclas de prueba pertenece al proceso del compositor recién creado. Mide hasta el evento de entrada del teclado en la superficie, observado en la traza temporal del cliente. El contenido de la ventana puede completarse después. Se escribe y borra una letra y se oculta con Escape. La prueba verifica que la superficie se cierra.
- Con `--frames` se inicia también un servidor PipeWire privado. Se verifica que la fuente de imagen pertenece al PID del GNOME de prueba. Se espera a recibir el editor centrado con su color final, el texto de ayuda y el botón de envío, y se comprueba el mismo cambio de texto y botón al escribir y borrar. La medida incluye la animación del escritorio y la entrega de la imagen a GStreamer. El monitor de 60 Hz limita la resolución temporal. El comparador descarta las imágenes. Si cambian el diseño, los colores o la escala, hay que revisar las regiones de detección.
- Cada ronda inicia un proceso por versión. El orden se invierte en las rondas pares. El arranque incluye iniciar el proceso con las cachés disponibles. La reapertura incluye lanzar la orden `--show` desde otra instancia. Las mediciones de memoria suman la parte proporcional de las páginas residentes (PSS) del proceso y sus descendientes, incluidos los procesos WebKit. Quedan fuera el compositor, los servicios externos y la memoria exclusiva de vídeo. Se muestrea también la CPU durante dos segundos con la ventana oculta.

## Resultados en este equipo

Ubuntu 26.04.1 LTS, Linux 7.0.0-56-generic x86-64, Ryzen 9 9950X3D. Monitor virtual de 1920 × 1080, GNOME Shell 50.1, PipeWire 1.6.2 y WirePlumber 0.5.13. Xvfb usó Mesa por software. Tauri usó GTK 3.24.52 y WebKitGTK 2.52.6. Ambos binarios se compilaron con Rust 1.101.0, LTO, optimización por tamaño y una unidad de generación de código.

Cada serie tiene 8 arranques y 64 reaperturas por cliente. La columna de cambio compara las medianas de GPUI con las de Tauri. El p95 de las reaperturas corresponde a la observación 61 de 64 ordenadas de menor a mayor. Los arranques se hicieron con las cachés disponibles. Ocho observaciones son insuficientes para caracterizar los extremos de esa distribución.

### GNOME Wayland con lectura de fotogramas

| Medida | Tauri | GPUI | Cambio |
| --- | ---: | ---: | ---: |
| Arranque hasta ver el editor, mediana | 691,02 ms | 416,57 ms | −39,7 % |
| Reapertura hasta ver el editor, mediana | 222,41 ms | 189,46 ms | −14,8 % |
| Reapertura hasta ver el editor, p95 | 225,60 ms | 202,79 ms | |
| Tecla hasta cambio visible al reabrir, mediana | 32,47 ms | 32,33 ms | −0,4 % |
| Tecla hasta cambio visible al reabrir, p95 | 32,68 ms | 32,62 ms | |

La diferencia de 0,14 ms al escribir está por debajo de la resolución de un fotograma y se interpreta como empate. En la primera ejecución de esta serie el editor tardó 681,7 ms en Tauri y 681,0 ms en GPUI. La ventaja en la mediana de arranque apareció en los procesos posteriores.

La captura también afecta al entorno de medida. En esta serie, con el panel abierto, la mediana de PSS fue de 259,40 MiB para Tauri y 131,19 MiB para GPUI. Para comparar el consumo habitual se usa la serie siguiente, sin transmisión de imágenes.

### GNOME Wayland sin capturar fotogramas

| Medida | Tauri | GPUI | Cambio |
| --- | ---: | ---: | ---: |
| Arranque hasta recibir el foco, mediana | 237,28 ms | 266,37 ms | +12,3 % |
| Reapertura hasta recibir el foco, mediana | 53,99 ms | 25,29 ms | −53,2 % |
| Reapertura hasta recibir el foco, p95 | 58,16 ms | 33,43 ms | |
| PSS con el panel abierto, mediana | 242,02 MiB | 113,10 MiB | −53,3 % |
| PSS con la ventana oculta, mediana | 244,57 MiB | 116,03 MiB | −52,6 % |

En la serie con captura, las medianas de foco al arrancar fueron 253,88 ms para Tauri y 247,85 ms para GPUI. El orden se invirtió entre las dos series. La ventaja de GPUI al recuperar el foco con el proceso residente sí se mantuvo en ambas.

### X11 con Xvfb

| Medida | Tauri | GPUI | Cambio |
| --- | ---: | ---: | ---: |
| Arranque hasta ver el editor, mediana | 760,32 ms | 129,53 ms | −83,0 % |
| Reapertura hasta ver el editor, mediana | 21,36 ms | 5,32 ms | −75,1 % |
| Reapertura hasta ver el editor, p95 | 46,13 ms | 5,74 ms | |
| Tecla hasta cambio visible al reabrir, mediana | 27,68 ms | 15,03 ms | −45,7 % |
| Tecla hasta cambio visible al reabrir, p95 | 42,72 ms | 17,22 ms | |
| PSS con el panel abierto, mediana | 295,71 MiB | 168,92 MiB | −42,9 % |
| PSS con la ventana oculta, mediana | 294,77 MiB | 167,19 MiB | −43,3 % |

La CPU en reposo tuvo mediana del 0 % en ambos clientes y entornos. Con muestras de dos segundos y resolución aproximada de 0,5 puntos, estas pruebas no distinguen consumos pequeños. El ejecutable GPUI ocupa 27,0 MiB y el de Tauri, 11,8 MiB. El tamaño del fichero excluye las bibliotecas del sistema como WebKitGTK.

## Cobertura y límites

- Se ejecutaron los dos binarios de producción simultáneamente en X11. Ambos paneles midieron 704 × 520 y, con el perfil de prueba, las dos barras rápidas midieron 704 × 169. Se ocultó y reabrió GPUI con el atajo propio mientras Tauri seguía visible. El archivo de configuración de referencia quedó idéntico, byte por byte. También se inspeccionaron la vista de 420 × 350 y el primer inicio sin perfil.
- En la interfaz nativa se probaron los cambios de idioma y tema, la escritura en varias líneas, el autocompletado de comandos, la vista previa de una captura pegada, la expansión del panel y la recuperación del borrador al ocultar y volver a abrir. Se adjuntó el README del proyecto con `Ctrl+O` mediante el selector real de `xdg-desktop-portal-gtk`, sin enviar el archivo.
- En desarrollo se hicieron dos consultas reales mediante una conexión temporal de OpenRouter con `openai/gpt-4o-mini`. Se comprobó la recepción de una tabla y un bloque de Rust, la copia de la respuesta Markdown al portapapeles y el modo de lectura. En un chat nuevo se pegó una captura del lanzador de prueba. El modelo identificó los cinco primeros caracteres visibles, «Pregu». Estas dos consultas quedan fuera de las mediciones.
- Pasaron la compilación de producción, el formato y Clippy para el proyecto nativo. Se ejecutaron las tres pruebas reutilizadas del adaptador de credenciales, incluida una escritura, lectura y eliminación con un Secret Service real y temporal. La integración gráfica de GPUI solo solicita lectura del llavero de Velt.
- La voz, la bandeja, el actualizador y la gestión persistente de conexiones siguen en Tauri. Los iconos de voz aparecen atenuados y su ayuda remite a esa versión. Los dos procesos tienen cargas distintas. La comparación mide el conjunto de cada aplicación y no permite atribuir toda la diferencia al motor gráfico.
- Queda por validar el uso cotidiano con otras ventanas, varios monitores, escalado fraccionario, lectores de pantalla y más proveedores. Las pruebas virtuales no cuantifican la latencia física del teclado o de la pantalla, el coste de una conversación larga ni el tiempo de inferencia.
