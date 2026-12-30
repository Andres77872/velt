# Interrumpir una respuesta en Velt

> **Registro histórico.** Esta etapa documenta las dos interfaces que se compararon. La [migración a GPUI](MIGRACION_GPUI.md) recoge el estado actual de la aplicación, los instaladores y las verificaciones.

[VEL-7](https://arz.youtrack.cloud/issue/VEL-7) · 29 de diciembre de 2026 · [Optimización del motor](OPTIMIZACION_LLAMADAS.md) · [Experimento con Live 3](LIVE3.md) · [Publicación](PUBLICACION.md)

**El corte de la voz se adelantó unos 968 ms en la mediana conjunta.** Antes se observó un corte en cinco de seis intervenciones breves con voz de Fish y solo tres respuestas correctas. La versión final cortó y contestó «Verde» en las seis. El tiempo hasta la respuesta siguiente cambió poco. Se mantiene el motor actual como predeterminado y Live 3 como opción experimental.

## Qué se midió

El cliente abrió una llamada con el perfil de OpenRouter `openai/gpt-4o-mini`, reconocimiento de Fish `transcribe-stream-2`, síntesis `s3-pro` en modo equilibrado y voz Clara. En la configuración privada se omitió el campo de motor para comprobar el valor por defecto. La aplicación registró `cascade`. La comprobación separada de Live 3 seleccionó explícitamente ese motor. La elección se conserva en los ajustes de cada cliente y entra en vigor en la siguiente llamada.

- Con **«Explica las cuatro estaciones del año en frases cortas»** se inició una respuesta suficientemente larga. Unos 500 ms después de detectar el primer sonido se inició la generación de **«Detente y di solamente verde»**. El tiempo de arranque del generador queda fuera del tiempo de corte.
- **Corte audible** mide desde el inicio efectivo de la segunda voz hasta el último bloque activo de la primera respuesta. Se cuenta el último sonido aunque sea breve. Un turno que siguió sonando sin corte se marca como ausente.
- **Respuesta siguiente** mide desde el final efectivo de la segunda voz hasta el primer bloque activo nuevo. Los fallos de comprensión que producen voz cuentan en latencia y se identifican por separado. Si no hubo respuesta, la medida se deja en blanco.
- **Respuesta normal** mide desde el último bloque de «Responde solamente con la palabra azul» hasta el primero de la salida. La apertura de la llamada se mide aparte.

### Resultado de la orden breve con Fish

Se generó cada entrada en directo con la voz predeterminada de S3 Pro. Los dos buses de audio estaban separados y la cancelación de eco estaba activa. Tres intentos por cliente y revisión. Las medianas condicionales usan solo los casos con resultado medible.

| Cliente | Revisión | Cortes | Mediana del corte | Siguiente voz | «Verde» | Orden literal |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| GPUI | Anterior | 2/3 | 1.673 ms | 1.766 ms | 1/3 | 0/3 |
| GPUI | Final | 3/3 | **392 ms** | 1.782 ms | **3/3** | 2/3 |
| Tauri | Anterior | 3/3 | 868 ms | 1.604 ms | 2/3 | 0/3 |
| Tauri | Final | 3/3 | **409 ms** | 1.646 ms | **3/3** | 2/3 |

En conjunto, el corte pasó de 1.363 ms a 395 ms, una reducción del 71 % entre los cortes medibles. La mediana de la siguiente voz pasó de 1.731 a 1.714 ms. En los seis ensayos finales la entrada duró entre 2,08 y 2,42 segundos. El cierre de transcripción se confirmó entre 569 y 846 ms después de terminar la voz. El modelo y la síntesis aún necesitan tiempo para responder.

| Cliente | Intento | Antes, corte | Final, corte | Antes, segunda voz | Final, segunda voz |
| --- | ---: | ---: | ---: | ---: | ---: |
| GPUI | 1 | 1.395 ms | 398 ms | 1.731 ms | 1.492 ms |
| GPUI | 2 | 1.950 ms | 383 ms | 1.801 ms | 1.823 ms |
| GPUI | 3 | Sin corte | 392 ms | Sin respuesta | 1.782 ms |
| Tauri | 1 | 1.363 ms | 392 ms | 1.598 ms | 1.646 ms |
| Tauri | 2 | 868 ms | 409 ms | 1.604 ms | 1.497 ms |
| Tauri | 3 | 831 ms | 430 ms | 2.630 ms | 2.049 ms |

Los intentos se agrupan por orden dentro de cada revisión. Cada llamada tuvo audio nuevo. La transcripción final conservó literalmente la orden en cuatro de seis ocasiones. En las otras dos aparecieron «Conta» y «Votante» como primera palabra. Ambas conservaron «di solamente verde» y el modelo respondió con el color pedido.

## Por qué se perdían los turnos

1. **Inicio atenuado por la cancelación de eco.** En una reproducción de Tauri con eSpeak, durante los primeros 200 ms de solapamiento el nivel medio de entrada fue 1.903 RMS en PCM de 16 bits y a la salida del procesador fue 0. Sin audio de vuelta hacia el micrófono, el ajuste inicial de AEC3 suprimía voz cercana. En el ensayo con eco realimentado hubo señal de entrada en 18 de los primeros 22 bloques. Desactivar la cancelación o reducir la supresión de forma permanente dejó pasar falsos cortes.
2. **Pérdida de la decisión de turno.** Al recuperar la frase completa, Fish aún podía clasificarla como fondo y emitir `user_turn=false`. En las pruebas intermedias llegaron los 29 caracteres de la orden y una sola consulta al modelo. Sugerir vocabulario al reconocedor llegó a provocar «detente» con solo eco. Se descartó esa variante.
3. **Sonido al descartar una pausa.** En el tercer intento intermedio de Tauri la salida cesó a los 452 ms. A los 3.040 ms se descartó la respuesta pausada. El monitor detectó dos bloques activos a los 3.065 ms, antes del nuevo PCM a los 4.173 ms. El fundido generaba una rampa partiendo de la última muestra reproducida, aunque la voz ya estaba en silencio. Se conservó la medida completa de 3.065 ms en la serie intermedia.

## Cómo actúa la versión final

El [procesador de captura](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/dsp.rs) mantiene la ruta normal de Sonora y la detección de voz de Earshot. Solo si observa 20 bloques de 10 ms con salida audible y micrófono silencioso permite una segunda ruta AEC3 con menor ganancia inicial. La salida se considera activa desde 180 RMS y una entrada superior a 45 RMS en la medición inicial conserva el perfil normal. Los umbrales se expresan en PCM de 16 bits. La segunda ruta usa reducción de ruido, filtro de paso alto y control de ganancia, y solo se procesa cuando se necesita.

En el trayecto aislado se admiten 21 bloques de alta confianza entre los 26 más recientes, de 16 ms cada uno. Con posible eco se mantiene la exigencia previa de 32 bloques consecutivos. Se atenúa primero la voz y se envía la entrada al ritmo de captura, conservando el preámbulo de 300 ms. El [coordinador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/orchestrator.rs) pausa la generación de reproducción correcta, avisa al reconocedor y conserva el audio pendiente. El control manual sigue cancelando de inmediato.

Tras 400 ms de silencio local, el procesador puede cerrar una interrupción confirmada con `finalize` después del último paquete de audio en la misma cola. Si existe retorno del altavoz exige además 160 ms de voz sostenida tras los 480 ms reservados a la cola acústica. Esta condición se añadió después de reproducir un turno perdido en GPUI con la orden completa y retorno atenuado. En los 320 ms que siguieron a esa cola, las 20 puntuaciones de confianza medidas estuvieron entre el 85 % y el 97 %.

El coordinador permite la preparación anticipada, comprueba el texto definitivo y conserva los filtros de contenido y de turno. Si el resultado es ruido o una intervención descartada se reanuda la respuesta. Si no hay actividad del reconocedor durante seis segundos, se abandona la pausa provisional. En una interrupción aceptada, el [reproductor](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/speaker.rs) vacía la cola en silencio si ya estaba pausado. En los 14 ensayos finales con una segunda petición hablada no hubo ningún bloque activo entre ese vaciado y el primer PCM siguiente.

La señalización sigue el contrato de [ASR en tiempo real de Fish](https://docs.fish.audio/api-reference/endpoint/websocket/asr-realtime) para `agent_speaking`, `user_turn_taken`, `committed` y `finalize`. Se mantiene [la cancelación local de eco](https://docs.fish.audio/features/echo-cancellation). En Live 3 el servidor conserva el control de turnos y de interrupciones.

## La espera en una pregunta sin interrupción

Se alternaron los clientes. Cada combinación tiene cuatro llamadas al mismo perfil. La primera corrección probó la pausa reversible antes de ajustar el vaciado y el caso de eco mezclado. Las últimas ocho llamadas se hicieron con la compilación definitiva.

| Cliente | Revisión | Sonido por repetición, ms | Mediana |
| --- | --- | --- | ---: |
| GPUI | Anterior | 2.739 · 1.891 · 1.780 · 1.753 | 1.835 ms |
| Tauri | Anterior | 1.797 · 1.956 · 1.742 · 1.736 | 1.769 ms |
| GPUI | Primera corrección | 1.764 · 3.594 · 1.732 · 1.720 | 1.748 ms |
| Tauri | Primera corrección | 1.706 · 1.763 · 1.759 · 1.759 | 1.759 ms |
| GPUI | Final | 1.785 · 1.738 · 1.761 · 1.765 | **1.763 ms** |
| Tauri | Final | 1.771 · 1.684 · 1.882 · 1.769 | **1.770 ms** |

Las medianas se calculan antes de redondear cada repetición. Los 7 ms entre clientes son inferiores a la duración de un bloque de audio. No hay evidencia suficiente para elegir una interfaz por latencia de voz. En la serie final los dos clientes necesitaron alrededor de 1,5 s para entregar el primer texto a síntesis y otros 0,28–0,30 s para emitir audio.

| Cliente final | Apertura de micrófono | Aviso anticipado | Turno admitido | Texto enviado a síntesis | De texto a sonido |
| --- | ---: | ---: | ---: | ---: | ---: |
| GPUI | 534 ms | 612 ms | 1.258 ms | 1.467 ms | 295 ms |
| Tauri | 455 ms | 638 ms | 1.407 ms | 1.504 ms | 276 ms |

El aviso, la admisión del turno y el envío a síntesis se miden desde el último sonido de la pregunta. La consulta al modelo puede comenzar con el aviso y solaparse con la confirmación de Fish. Son marcas acumuladas con medianas independientes, por lo que no se deben sumar. El tiempo de apertura va del clic al primer flujo de captura y queda fuera de la respuesta.

La serie anterior de GPUI tuvo un caso de 2.739 ms en el que la confirmación del turno llegó a los 2.414 ms. En otro caso de 3.594 ms durante la primera corrección, el turno ya estaba aceptado a los 1.433 ms, pero transcurrieron 1.836 ms entre dos fragmentos del modelo. El primer texto hacia la síntesis salió a los 3.308 ms. Se mantuvieron ambas observaciones.

## Pruebas de protección y compatibilidad

En las 14 peticiones habladas que interrumpieron una respuesta con la versión final, Velt admitió los 14 turnos y acertó en 13 respuestas. El fallo correspondió a la orden breve de eSpeak en GPUI. Los valores de cada casilla son observaciones individuales por cliente, aparte de la serie principal. En los ensayos con dos voces se muestran el corte y la espera posterior al final de la nueva pregunta, en ese orden.

| Situación | GPUI | Tauri | Resultado |
| --- | --- | --- | --- |
| Orden de Fish con eco atenuado | 816 / 1.621 ms | 437 / 1.813 ms | Dos respuestas «Verde». Reconoció «Cante» y «Votante» como primer verbo. |
| Orden breve de eSpeak | 431 / 1.567 ms | 430 / 1.870 ms | Dos turnos admitidos. GPUI recibió «Depende y solamente verde» y pidió aclaración. Tauri recibió «Depende y di solamente verde» y respondió el color. |
| Pregunta larga de eSpeak | 452 / 1.993 ms | 383 / 2.079 ms | Ambas respuestas dieron cinco. |
| Pregunta larga de Fish | 330 / 1.701 ms | 409 / 1.934 ms | Ambas respuestas dieron cinco. |
| Solo retorno de salida | 0 pausas | 0 pausas | Un turno y una respuesta en cada aplicación. |
| «Mmm» | Pausa de 881 ms | Pausa de 910 ms | Se recuperó la frase original. Hubo una sola solicitud al modelo en cada cliente. |
| Interrupciones deshabilitadas | 0 pausas | 0 pausas | Se mantuvo el turno original. |
| Micrófono silenciado y reactivado | 1 respuesta | 1 respuesta | Se envió la pregunta dos veces. Solo se procesó la que llegó después de reactivar el micrófono. |
| Pulsar para hablar | 2.021 ms | 1.817 ms | Una única finalización tras soltar la tecla, con respuesta audible. |
| Botón Interrumpir | 33 ms | Dentro del mismo bloque de 10 ms | En ambos se envió «Azul» a continuación y llegó otra respuesta. |
| Live 3 activado explícitamente | 1.919 ms | 2.955 ms | Las dos sesiones mostraron Live 3, emitieron «Azul» y notificaron cierre de respuesta. |

En el ensayo mixto se añadió un retorno de la salida con 65 ms de retardo solicitado y −18,06 dB. La segunda entrada llegó por un bus dedicado con un retardo solicitado de 25 ms. Su reloj se tomó antes de la mezcla. El control de eco puro devolvió la salida completa sin atenuación ni segunda voz. Estas condiciones se mantuvieron fuera de la mediana principal.

En la prueba manual se tomó como origen la recepción de la orden por el coordinador de voz. En Tauri el último bloque activo llegó 1 ms antes de esa marca, compatible con un hueco de la voz y la resolución de la medición. La señal «Mmm» todavía produce una pausa perceptible. No se recupera siempre la primera palabra y el reconocimiento de eSpeak ya confundía «Detente» al decirlo sin sonido del asistente.

## Entorno, trazabilidad y límites

Ubuntu 26.04.1 x86-64, GNOME 50.1 con Wayland y PipeWire 1.6.2. Los ensayos usaron un escritorio temporal, la ruta de interfaz de Velt, los proveedores reales y voces sintéticas generadas para cada llamada. No se capturó el micrófono personal, no se reprodujeron grabaciones ni se sustituyeron respuestas de los proveedores. Una mezcla digital no reproduce la acústica de una habitación ni los retardos de Bluetooth.

Se usaron copias privadas en perfil release con marcas de tiempo en los puntos de entrada de audio, reconocimiento, modelo, síntesis, cola y reproducción. Los binarios normales de Velt no incorporan estas marcas. Como base se utilizó el motor disponible al inicio de VEL-7, tras las pruebas de Live 3. La salida se detectó en PCM mono a 24 kHz por dos bloques consecutivos de 10 ms por encima de −46 dBFS. Los saltos del monitor y los huecos naturales de la voz limitan la precisión. El conteo de dos bloques no determina cuánto tiempo duró cada sonido.

Las series utilizaron monitores privados y la referencia guardada de Fish a través de una conexión filtrada al llavero. Las primeras sesiones de prueba crearon su propio llavero temporal. Tras el aviso del usuario se eliminó esa inicialización del entorno de medición. El acceso a la credencial de Velt se limitó a la lectura de elementos ya desbloqueados. Se contrastó la huella de la configuración original al terminar cada tanda completa.

Los CSV conservan las revisiones anterior, primera, con vaciado silencioso y final. Se incluyen tanto los fallos como los valores altos. Las pruebas exploratorias de ganancia y vocabulario se mantuvieron fuera de las medianas. Dos inicios de prueba con la credencial bloqueada no abrieron el flujo de voz. Una ejecución de respuesta corta recibió SIGTERM antes de emitir audio. Se retiró su perfil temporal y se repitió ese ensayo. No se incluyeron esas tres ejecuciones incompletas en las medidas.

El archivo de evidencia contiene tiempos relativos, actividad de los monitores, capturas con diálogos sintéticos y un verificador aritmético sin red. El verificador recalcula las medidas sin simular llamadas a proveedores. No contiene audio, identificadores del llavero, credenciales ni contenido de las conversaciones personales.

## Consumo del ensayo

El registro comparativo contiene 79 llamadas completas, repartidas en 23 anteriores, 20 intermedias y 36 finales. Otras 32 llamadas completas sirvieron para aislar parámetros de procesamiento, vocabulario y detección, y se documentan aparte en el CSV de diagnóstico. La cifra de capacidad de respuesta se calcula con el escenario y la revisión indicados en cada tabla.

| Grupo | Voz del cliente, estimación USD | Voz de entrada, estimación USD | OpenRouter observado USD | Solicitudes con recibo |
| --- | ---: | ---: | ---: | ---: |
| 79 comparaciones y controles | 0,29070 | 0,01242 | 0,00738 | 115/116 |
| 32 diagnósticos | 0,18984 | 0,00447 | 0,00337 | 44/48 |

En las 111 sesiones completas, los importes medidos o estimados suman **aproximadamente 0,51 USD**. Se trata de una estimación parcial. Faltaron cinco recibos de texto y no se valoraron las ejecuciones incompletas. La voz de entrada generada por Fish es un gasto de prueba, ajeno al uso normal del micrófono.

Se aplicaron [las tarifas de Fish vigentes el día del ensayo](https://docs.fish.audio/developer-guide/models-pricing/pricing-and-rate-limits) a la duración observada del WebSocket redondeada al segundo superior y a los bytes UTF-8 enviados a síntesis. El reconocimiento costaba 0,12 USD por hora de sesión, S3 Pro 15 USD por millón de bytes y Live 3 1 USD por hora de sesión. El reconocimiento cambia de tarifa el 1 de enero de 2027 a las 08:00 UTC. Para OpenRouter se sumó [el campo de consumo devuelto en cada respuesta](https://openrouter.ai/blog/tutorials/llm-cost-per-customer/).
