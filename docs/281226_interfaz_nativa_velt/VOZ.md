# Dictado, lectura y llamadas reales en Velt

> **Registro histórico.** Esta etapa documenta las dos interfaces que se compararon. La [migración a GPUI](MIGRACION_GPUI.md) recoge el estado actual de la aplicación, los instaladores y las verificaciones.

[VEL-5](https://arz.youtrack.cloud/issue/VEL-5) · Linux · 28 de diciembre de 2026 · Seguimiento de [los servicios de escritorio](SERVICIOS.md)

[Desglose de la latencia en llamada](#latencia-en-llamada-por-etapas) · 29 de diciembre de 2026

[Optimización del motor compartido, auditoría y nueva comparación de llamadas](OPTIMIZACION_LLAMADAS.md) · 29 de diciembre de 2026

[Fish Duplex Live 3 frente al motor actual, con latencia, interrupciones y costos](LIVE3.md) · 29 de diciembre de 2026

**GPUI consumió entre un 47 % y un 51 % menos de memoria en los tres recorridos de voz.** El dictado quedó listo antes en GPUI en las tres parejas. Tauri comenzó antes a leer la respuesta en las tres y produjo antes la primera señal de respuesta de llamada en dos de las tres. Las llamadas incluyeron el reconocimiento de voz, la generación de texto y la síntesis remota. La diferencia de tiempo no puede atribuirse solo a la interfaz.

## Resultados en GNOME Wayland

Se midieron tres rondas por función y cliente, 18 ensayos en total. Las dos primeras tablas muestran medianas. Los tiempos de lectura y llamada terminan al detectar voz en la salida y no al abrirse el dispositivo de reproducción.

| Intervalo | Tauri | GPUI | Diferencia de GPUI |
| --- | ---: | ---: | ---: |
| Fin del dictado hasta texto con Enviar activo | 768,46 ms | 608,97 ms | −159,49 ms |
| Escuchar hasta la primera señal de voz | 291,53 ms | 381,06 ms | +89,53 ms |
| Inicio de llamada hasta la apertura del micrófono | 436,36 ms | 472,87 ms | +36,51 ms |
| Fin de la pregunta hablada hasta el inicio de la respuesta | 2,660 s | 3,092 s | +0,432 s |
| Colgar hasta el cierre de la entrada | 22,64 ms | 15,28 ms | −7,36 ms |

| Función | PSS Tauri | PSS GPUI | CPU Tauri | CPU GPUI | Tiempo de CPU Tauri | Tiempo de CPU GPUI |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Dictado | 346,40 MiB | 182,55 MiB | 13,07 % | 2,01 % | 390 ms | 60 ms |
| Lectura | 375,65 MiB | 183,29 MiB | 9,18 % | 2,72 % | 330 ms | 100 ms |
| Llamada | 378,38 MiB | 183,84 MiB | 11,31 % | 2,69 % | 790 ms | 190 ms |

Los recursos se midieron dentro de cada recorrido. Las ventanas de medición se describen en el [método](#método). Estas cifras no son directamente comparables con las de la prueba local de nivel de micrófono, que no enviaba audio ni usaba una cuenta.

### Qué se verificó

- En los seis dictados se vio la frase completa «Hoy es un buen día para leer un libro» en el editor. El monitor de entrada registró 2,36 s de señal en todos.
- En las seis lecturas se comprobó el mismo texto y se observó una señal de salida de entre 2,59 y 2,69 s, hasta su finalización. La comprobación fue instrumental. No se puntuaron el timbre ni la pronunciación.
- Las seis llamadas de un turno abrieron los dispositivos, recibieron texto y voz, volvieron a escuchar y cerraron la captura y la reproducción al colgar. En dos ensayos por cliente se reconoció «azul». En el otro se vio «sur» en la transcripción y «Sur» en la respuesta. Se mantuvieron los seis en el cálculo, sin atribuir el error de reconocimiento a un cliente.

### Observaciones por ronda

| Ronda | Dictado Tauri | Dictado GPUI | Lectura Tauri | Lectura GPUI | Respuesta de llamada Tauri | Respuesta de llamada GPUI |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 1.027,68 ms | 873,14 ms | 291,53 ms | 412,04 ms | 2.659,68 ms · Sur | 4.234,97 ms · Azul |
| 2 | 707,23 ms | 608,97 ms | 285,50 ms | 381,06 ms | 2.942,22 ms · Azul | 2.699,46 ms · Sur |
| 3 | 768,46 ms | 577,40 ms | 316,90 ms | 345,82 ms | 2.611,59 ms · Azul | 3.091,53 ms · Azul |

En la tercera ronda de llamadas ambos clientes recibieron la misma transcripción y mostraron la respuesta «Azul». En esa pareja se midieron 2,61 s en Tauri y 3,09 s en GPUI. El intervalo completo entre la respuesta más rápida y la más lenta de GPUI fue de 1,54 s. La muestra sirve para describir este ensayo, no para predecir qué cliente contestará primero en otra conexión.

## Método

Se usaron las dos compilaciones optimizadas de [la comparación de escritorio](SERVICIOS.md#identidad-y-alcance-de-las-mediciones), con la misma versión de Rust y los mismos binarios. Los clientes se ejecutaron por turnos en Ubuntu 26.04.1 x86-64, GNOME Shell 50.1 y PipeWire 1.6.2. El monitor privado de Mutter tenía 1920 × 1080 a 60 Hz. Se midieron las ventanas visibles, incluidos los procesos hijos de WebKit en Tauri.

- Cada pareja de pruebas compartió un escritorio temporal y los mismos dispositivos de entrada y salida. Cada cliente arrancó en un proceso nuevo. Se alternó el orden entre rondas. En la serie final, Tauri empezó las rondas 1 y 3 del dictado y GPUI empezó la 2. En lectura y llamada se invirtió ese orden.
- Los clientes consultaron la referencia de Fish Audio de la configuración de Velt. Se filtró D-Bus para que solo pudieran leer del llavero. Los servicios no relacionados, incluida la bandeja, quedaron fuera de esta prueba. Se usó una clave de prueba de OpenRouter solo en memoria para generar las respuestas con `openai/gpt-4o-mini`. Se desactivaron la búsqueda, las sugerencias, las notificaciones y la consulta de actualizaciones. No se enviaron conversaciones previas ni audio del entorno. Se comprobó que el archivo de configuración original quedó idéntico.
- eSpeak NG 1.52.0 generó las frases en español en cada ejecución, a 145 palabras por minuto. Se dirigió la señal en vivo al monitor virtual de entrada. Otro monitor midió la salida del asistente sin conectarla al de entrada. Los dos proveedores se usaron a través de Velt, sin reemplazar servicios ni reproducir respuestas grabadas.
- Para reconocer la presencia de voz se observaron bloques de 10 ms de audio mono PCM de 16 bits a 24 kHz. Se exigieron dos bloques consecutivos con nivel eficaz superior a −46 dBFS. Se conservan medidas de nivel y tiempo, sin audio crudo. Los medidores y el compositor son externos al consumo contabilizado.
- La memoria es PSS, que reparte las páginas compartidas entre procesos. En dictado se observó antes de enviar la frase. En lectura y llamada se observó mientras el cliente reproducía la respuesta. La CPU suma tiempo de usuario y sistema de los procesos del cliente, con el 100 % equivalente a un núcleo lógico. El uso gráfico externo y la memoria exclusiva de vídeo quedan fuera de PSS.
- La ventana de CPU del dictado abarca la captura local de la frase, hasta antes de pedir la transcripción. En lectura cubre desde antes del clic hasta el cierre de la reproducción. En llamada va desde el inicio de la frase hasta unos 880 ms de silencio tras la respuesta. Las dos últimas ventanas incluyen espera de red, por lo que se indica también el tiempo de CPU consumido.

### Dictado

Se activó el dictado por pulsación con F8 y el envío automático desactivado. La frase fue «Hoy es un buen día para leer un libro». Al terminar se pulsó F8 otra vez. Se usó la [transcripción de audio por lotes](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/rest.rs) con `transcribe-2-pro` y el idioma `es`.

Se midió desde la segunda pulsación hasta el primer fotograma con el texto y el botón de envío activo. La detección compara los píxeles de la línea de texto con el resultado de esa ejecución, permitiendo su desplazamiento vertical. Se revisó la frase de cada captura. La cifra incluye el cierre del micrófono, la consulta al llavero, la petición de red y el dibujo del resultado.

### Lectura de una respuesta

Se pidió al modelo que devolviese «El cielo es azul y el mar es tranquilo». Se comprobó el texto en cada cliente y se pulsó Escuchar sobre esa respuesta ya terminada. Se utilizó [la lectura de Velt](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/read_aloud.rs) con la voz configurada, `s3-pro`, latencia equilibrada y velocidad 1. La medición termina al llegar la primera señal de voz a la salida de PipeWire. El tiempo de generación de la respuesta de texto queda fuera de esa medición.

### Llamada en manos libres

Se pulsó el botón de llamada de la interfaz. La [conexión de Velt](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/mod.rs) abre el reconocimiento de Fish Audio antes de iniciar el micrófono. Se midió por separado el tiempo desde la pulsación hasta que PipeWire registró la captura del cliente.

Se envió por voz «Responde solamente con la palabra azul». Las llamadas utilizaron `transcribe-stream-2`, detección automática de fin de turno, cancelación de eco, interrupción por voz y síntesis en directo. Se midió desde el final audible de la frase de entrada hasta el comienzo audible de la respuesta. El intervalo incluye detectar el final de turno, transcribir, consultar al modelo, sintetizar, transportar y reproducir. Con Ctrl + J se inspeccionaron la transcripción y la respuesta que muestra Velt. Se colgó con Esc y se comprobó que el proceso liberase sus dos flujos de audio. La detección de apertura y cierre incluye el sondeo de PipeWire cada 5 ms y el coste de ejecutar `pactl`.

## Control de la medición

Se excluyeron de las medianas los ensayos exploratorios de dictado y llamada. Se conservó la lectura porque no utiliza la señal artificial de entrada.

1. En Tauri, «Dictado insertado» desplaza el editor. El primer detector, que buscaba el texto en una posición fija, registró unos 4,3 s porque esperaba a que desapareciera el aviso. Los fotogramas mostraron el texto mientras el aviso seguía visible. Se corrigió el detector y se repitió la serie.
2. En una prueba de GPUI faltó «Hoy». El monitor registró 2,18 s de señal frente a 2,27 s en los demás ensayos iniciales. Con Velt cerrado, ocho comprobaciones de la entrada mostraron una duración de 2,27 s frente a 2,36 s en la fuente. Al consumir los 44 bytes de cabecera WAV con un lector con búfer, quedaron retenidos 4.052 bytes de PCM antes de transferir la tubería a `paplay`. Son 91,88 ms en mono a 22.050 Hz. Se desactivó ese búfer en [el generador de la prueba de escritorio](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/desktop_services.py) y en el ensayo remoto. Cuatro controles locales recuperaron los 2,36 s de señal y el consumidor recibió todos los bytes. El comparador local volvió a pasar en Wayland con la corrección, incluidos el registro de la bandeja, la consulta de actualizaciones y la prueba del micrófono de ambos clientes. La pérdida observada en el generador no identifica por sí sola la causa de la omisión aislada.
3. Se comprobaron también los tres recorridos en un servidor X11 privado con renderizado por software. Los resultados de X11 y los ensayos de ajuste se excluyeron de las medianas de Wayland.

Contando la puesta a punto, los controles de X11 y las repeticiones, se ejecutaron 18 dictados, 8 lecturas y 14 llamadas breves entre los dos clientes. Se usó la cuenta de Fish Audio autorizada para estas pruebas. Estas cantidades cuentan recorridos de la interfaz y no equivalen a unidades facturadas. No se consultó el saldo ni el coste monetario.

La prueba cubre llamadas de un turno, respuestas breves y una sola voz. No mide la calidad percibida por una persona, el eco de una habitación, los controladores de un micrófono físico, Bluetooth ni el rendimiento en conversaciones largas. Las muestras incluyen la variabilidad de Fish Audio, OpenRouter y la red. Con tres rondas, una diferencia de tiempo no permite aislar el efecto del motor gráfico.

## Latencia en llamada por etapas

El 29 de diciembre se midió el recorrido de una pregunta en manos libres desde el último sonido de entrada hasta la primera señal de respuesta en PipeWire. **Entre el 49 % y el 58 % del tiempo transcurrió antes de que Velt aceptara la transcripción definitiva.** Entre la llamada más rápida y la más lenta hubo 1,65 s de diferencia. De ellos, 1,20 s se acumularon en esa primera etapa. Ambas llamadas fueron de Tauri.

Los 432 ms de diferencia entre las medianas del día 28 siguen sin poder atribuirse a una etapa concreta. Aquellas seis llamadas carecían de mediciones internas. En sus tres parejas respondió antes el cliente que se probó en segundo lugar. En dos parejas incluso cambió la palabra reconocida. El orden y la variabilidad de red y proveedores impiden aislar el efecto de la interfaz con esa muestra.

### Cuatro llamadas completas del día 29

Cada columna corresponde a una ejecución con transcripción y respuesta «Azul» verificadas en pantalla. Los valores son milisegundos redondeados por separado.

| Intervalo | Tauri 1 | GPUI 1 | GPUI 2 | Tauri 3 |
| --- | ---: | ---: | ---: | ---: |
| Fin de la voz → transcripción definitiva de Fish | 2.661 | 1.481 | 1.593 | 1.462 |
| Transcripción aceptada → primer texto del modelo | 924 | 760 | 852 | 821 |
| Primer texto → inicio de la conexión de síntesis | 70 | 9 | 38 | 9 |
| Abrir el WebSocket de Fish y enviar el texto | 642 | 473 | 438 | 396 |
| Texto enviado → primer bloque de audio decodificado | 291 | 287 | 262 | 263 |
| Primer bloque → primera señal en la salida local | 22 | 17 | 21 | 7 |
| **Total** | **4.612** | **3.027** | **3.204** | **2.958** |

**Fin de turno.** [GPUI](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/voice.rs#L174) y [Tauri](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/audio.rs#L178) llaman al [mismo servicio de voz](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/mod.rs#L58). Al abrir la llamada, Velt recupera la clave y establece la conexión de reconocimiento antes de abrir el micrófono. Ese tiempo queda fuera de la tabla. El último bloque con señal se entregó al WebSocket entre 38 y 59 ms después del final detectado en la entrada. Fish envió un aviso provisional (`EagerEndOfTurn`) entre 521 y 1.169 ms antes de la confirmación. El [coordinador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/orchestrator.rs#L433) espera a recibir y aceptar `Committed` para [preguntar al modelo](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/orchestrator.rs#L536). Desde la aceptación hasta iniciar la petición HTTP pasaron menos de 0,2 ms en los cuatro casos.

Los [1,84 s de audio posterior a la voz](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/dsp.rs#L45) permiten seguir enviando señal para detectar el final. El [límite de silencio de 5 s](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/mod.rs#L47) se configura en [modo automático](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/asr_ws.rs#L111). Ninguno impone una espera mínima de esa duración para preguntar al modelo. En tres llamadas la pregunta salió antes de 1,60 s.

**Respuesta y síntesis.** La consulta a OpenRouter se midió hasta que el coordinador recibió el primer fragmento de texto. «Azul.» queda por debajo del [mínimo de 20 caracteres para el primer fragmento](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/filter.rs#L204). Las cuatro síntesis arrancaron al [completarse la respuesta](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/orchestrator.rs#L290). La espera adicional desde el primer texto fue de 9 a 70 ms. Después, Velt [abre un WebSocket por respuesta](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/tts_ws.rs#L97). Abrirlo y enviar el texto tardó más que recibir el [primer bloque de audio](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/tts.rs#L245) a partir de ese envío. La lectura independiente parte de texto ya disponible y usa otra ruta. El dictado termina al obtener texto. Ninguno incluye toda esta secuencia.

### Qué probar primero

Evaluaría abrir la conexión de síntesis mientras el modelo prepara la respuesta, después de confirmar la pregunta. Los 396–642 ms medidos son el tramo que podría solaparse. El ahorro efectivo requiere otra comparación que incluya cancelaciones, errores y respuestas sin texto. Usar el aviso provisional para empezar a responder exige probar pausas y reanudaciones, porque el usuario podría seguir hablando.

### Método y límites del diagnóstico

Se compilaron copias temporales optimizadas de los dos clientes con Rust 1.101.0 y marcas de tiempo en el motor compartido. Se repitió la frase del día 28 con eSpeak NG, dos monitores virtuales independientes, GNOME Wayland, Fish Audio real (`transcribe-stream-2` y `s3-pro` en modo equilibrado) y OpenRouter real (`openai/gpt-4o-mini`). Se utilizó la referencia de Fish de Velt mediante acceso de solo lectura al llavero y una credencial de prueba del modelo en memoria. No se modificaron los ajustes originales ni la lógica de producción.

Se iniciaron cinco llamadas adicionales. El orden fue Tauri 1, GPUI 1, GPUI 2 y Tauri 2. El entorno de prueba se cerró después de recibir audio en Tauri 2 y antes de guardar la medición de salida. Se repitió solo esa llamada en otra sesión como Tauri 3. Se excluyó Tauri 2 de la tabla. Para comparar las dos parejas en condiciones equivalentes se dispone de un intervalo interno, desde el último bloque con señal capturado por Velt hasta el primer bloque de respuesta decodificado. En la primera pareja fueron 4,595 s en Tauri y 3,009 s en GPUI. En la segunda fueron 3,178 s en GPUI y 2,905 s en Tauri. Cambió cuál fue más rápido.

La medición externa usa los mismos bloques de 10 ms y umbral de −46 dBFS del día 28. La diferencia entre el reloj de las marcas y el reloj monotónico varió como máximo 3 µs en los cuatro turnos completos. El procesamiento por bloques y la entrega del monitor limitan la precisión de las marcas acústicas. Los intervalos remotos incluyen transporte y procesamiento. Desde el cliente no se pueden separar los tiempos internos de los proveedores de los de la red. Estos ensayos describen respuestas de una palabra y un turno por proceso.
