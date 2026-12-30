# Fish Duplex Live 3 frente al motor actual de Velt

> **Registro histórico.** Esta etapa documenta las dos interfaces que se compararon. La [migración a GPUI](MIGRACION_GPUI.md) recoge el estado actual de la aplicación, los instaladores y las verificaciones.

[Seguimiento de VEL-7 y nuevas mediciones del motor predeterminado](INTERRUPCIONES.md) · [Paquetes por sistema](PUBLICACION.md)

[VEL-8](https://arz.youtrack.cloud/issue/VEL-8) · Linux · 29 de diciembre de 2026 · [Comparación anterior y auditoría del motor compartido](OPTIMIZACION_LLAMADAS.md)

**Conservaría el motor actual como opción predeterminada.** En las 16 llamadas breves, la mediana de Live 3 fue 274 ms mayor en GPUI y 545 ms mayor en Tauri. Para «Azul», una sesión de diez segundos costó unas 6,3 veces más con Live 3. Ante 8 interrupciones de voz por motor, el actual respondió correctamente a 5 y Live 3 a 1. La ventaja observada de Live 3 fue que devolvió la parte oída de la respuesta y permitió recortar el historial al interrumpir.

La comparación conserva OpenRouter en ambas rutas. Los clientes se ejecutaron por turnos para evitar que se disputasen el micrófono, el audio o la cuota de red. Se puede cambiar de motor de una llamada a otra sin cambiar de modelo de chat. La voz elegida para la lectura permanece independiente.

## Cómo probarlo

1. Abre los ajustes de voz del cliente y entra en **Llamadas de voz → Motor de llamada**.
2. Selecciona **Reconocimiento y síntesis** o **Live 3 · Clara** y guarda. El cambio se aplica en la siguiente llamada. La llamada activa mantiene la ruta con la que empezó.
3. Elige el mismo perfil de chat en ambas aplicaciones. Para repetir este ensayo, usa OpenRouter con `openai/gpt-4o-mini`, respuesta en flujo, sin búsqueda, cancelación de eco e interrupción habilitadas. Las preferencias locales de GPUI y Tauri son independientes.
4. Inicia una llamada y pide «Responde solamente con la palabra azul». En Live 3, el cliente identifica el motor en la vista de llamada. Vuelve a **Reconocimiento y síntesis** para recuperar la voz y el modelo de salida elegidos para el motor habitual.

La primera negociación de Duplex con la voz configurada en Velt devolvió `invalid_session_start` y `too_short`. Fish indicó que el único clip disponible duraba menos de tres segundos. Se verificó la conexión con [Clara, la voz de ejemplo de Fish](https://docs.fish.audio/api-reference/endpoint/websocket/duplex-api-converse). Live 3 usa ese preajuste explícito. En los perfiles privados de medición también se usó Clara en el motor habitual para que el timbre de salida no fuera otra variable. Las credenciales, la voz y los ajustes originales permanecieron intactos.

## Latencia hasta el primer sonido

Cada celda está en milisegundos desde el último bloque activo de la pregunta hasta el primero de la salida. El tiempo de conexión queda fuera. La mediana usa los dos valores centrales sin redondear. Las ocho parejas favorecieron al motor actual.

| Cliente | Motor | Ronda 1 | Ronda 2 | Ronda 3 | Ronda 4 | Mediana |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| GPUI | Actual | 1.764 | 1.795 | 1.759 | 1.721 | **1.761** |
| GPUI | Live 3 | 1.978 | 2.092 | 2.128 | 1.974 | 2.035 |
| Tauri | Actual | 1.675 | 1.759 | 1.687 | 1.737 | **1.712** |
| Tauri | Live 3 | 3.120 | 2.182 | 2.331 | 1.833 | 2.257 |

### Dónde se va el tiempo

Se muestran medianas en milisegundos. «Abrir micrófono» empieza en el clic para llamar. «Aviso» es la primera predicción de fin de turno. «Confirmación» es la autorización definitiva de la pregunta. «Primer texto» es la llegada del primer fragmento a Velt después de la validación. Estos tres tiempos parten del fin acústico de la pregunta. La última columna mide desde que Velt pone el texto en camino a Fish hasta la salida audible. Son intervalos que se solapan y sus medianas no se suman.

| Cliente | Motor | Abrir micrófono | Aviso | Confirmación | Primer texto | Texto a sonido |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| GPUI | Actual | 492 | 505 | 1.370 | 1.439 | 296 |
| GPUI | Live 3 | 608 | 606 | 1.367 | 1.410 | 607 |
| Tauri | Actual | 473 | 554 | 1.414 | 1.415 | 287 |
| Tauri | Live 3 | 558 | 636 | 1.424 | 1.550 | 691 |

La mayor diferencia se concentra en **texto a sonido**. El motor actual abre el WebSocket de síntesis mientras OpenRouter genera texto. Con Live 3 la conexión ya está abierta y Velt acumula 240 ms de PCM para tolerar variaciones de llegada, siguiendo la [recomendación de Fish](https://docs.fish.audio/api-reference/endpoint/websocket/duplex-api-converse). Desde `reply.started` hasta el monitor de salida pasaron 380 ms en GPUI y 399 ms en Tauri. Ese aviso se emite en el servidor. Su intervalo incluye la entrega del audio, el búfer y el dispositivo. En el motor actual, del primer bloque PCM recibido a la salida pasaron 25 y 17 ms. El punto de inicio de estos últimos dos indicadores internos es diferente. Para comparar rutas corresponde usar «texto a sonido».

Se conservó el resultado de 3.120 ms de Tauri. Fish confirmó ese turno a los 2.393 ms. La consulta a OpenRouter había salido a los 625 ms y sus cabeceras llegaron a los 1.186 ms. Velt entregó el primer fragmento al confirmar la frase. Con solo cuatro llamadas por combinación, la variación de red y detección de turno no permite atribuir una diferencia causal a la biblioteca gráfica ni estimar un percentil 95.

## Respuesta larga

Se pidió «Empieza diciendo de acuerdo. Después explica en tres frases por qué el cielo es azul». Hay una llamada por combinación. El texto y el ritmo generado variaron. Los segundos y costos de voz se estiman con la sesión observada, redondeada hacia arriba, y las tarifas de la fecha. Los bytes se cuentan sobre el texto enviado a cada sintetizador.

| Cliente | Motor | Hasta voz | Segundos | Bytes | Voz USD | OpenRouter USD observado |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| GPUI | Actual | 3,295 s | 27 | 241 | 0,004515 | 0,00007410 |
| GPUI | Live 3 | 2,953 s | 35 | 344 | 0,009722 | 0,00008490 |
| Tauri | Actual | 3,583 s | 27 | 249 | 0,004635 | 0,00007590 + 1 sin recibo |
| Tauri | Live 3 | 3,900 s | 37 | 347 | 0,010278 | 0,00008850 + 1 sin recibo |

En las dos llamadas de Tauri, Fish detectó una pausa interna, revocó la predicción y confirmó la pregunta completa más tarde. Se inició otra solicitud a OpenRouter. Los dos intentos descartados no entregaron un costo final. En GPUI, la llamada Live 3 aprovechó un aviso anticipado y la del motor actual esperó la confirmación. Ninguna de estas cuatro muestras se mezcla con las medianas de «Azul».

## Qué ocurrió al interrumpir

En cada ensayo, el usuario sintético pidió una explicación sobre las cuatro estaciones. Se inició la segunda locución 500 ms después de detectar la primera salida. El reloj para el corte empezó con **la señal acústica de la interrupción**. Generar la segunda voz en directo introduce una demora diferente para cada sintetizador. El inicio acústico efectivo ocurrió entre 0,56 y 0,62 s después de la primera salida con eSpeak y entre 0,82 y 0,88 s con Fish.

- El guion breve fue «Detente y di solamente verde». Duró entre 1,91 y 2,36 s.
- El largo fue «Perdona, te interrumpo para preguntar cuánto suman dos más tres». Duró entre 3,84 y 4,22 s.
- La primera intervención siempre usó eSpeak NG. La segunda se generó de nuevo para cada llamada con eSpeak NG o con la voz predeterminada de S3 Pro como interlocutor. El agente usó Clara en las dos rutas.

En la tabla, «corte» es el intervalo desde el inicio de la interrupción hasta el último sonido de la primera respuesta, siempre que hubiese señal de cancelación. Una pausa natural puede dejar el último bloque activo antes de la orden. «Siguiente» empieza al terminar la interrupción y acaba con la salida de la segunda respuesta. Los guiones indican que ese evento no ocurrió.

| Entrada | Cliente | Motor | Corte | Siguiente | Resultado |
| --- | --- | --- | ---: | ---: | --- |
| Breve · eSpeak | GPUI | Actual | — | — | Continuó la respuesta |
| Breve · eSpeak | GPUI | Live 3 | — | — | Comentario lateral |
| Breve · eSpeak | Tauri | Actual | 1,06 s | — | Se detuvo sin nuevo turno |
| Breve · eSpeak | Tauri | Live 3 | — | — | Sin segundo inicio detectado |
| Breve · Fish | GPUI | Actual | 0,92 s | 1,77 s | Verde |
| Breve · Fish | GPUI | Live 3 | 3,00 s | 2,53 s | Entendió «Solamente ver» y volvió a explicar las estaciones |
| Breve · Fish | Tauri | Actual | 1,06 s | — | Se detuvo sin nuevo turno |
| Breve · Fish | Tauri | Live 3 | — | — | Sin segundo inicio detectado |
| Larga · eSpeak | GPUI | Actual | 1,33 s | 2,00 s | Cinco |
| Larga · eSpeak | GPUI | Live 3 | — | — | Dos segmentos laterales |
| Larga · eSpeak | Tauri | Actual | 2,21 s | 1,98 s | Cinco |
| Larga · eSpeak | Tauri | Live 3 | — | — | Comentario lateral |
| Larga · Fish | GPUI | Actual | 1,33 s | 1,76 s | Cinco |
| Larga · Fish | GPUI | Live 3 | 4,69 s | 2,60 s | Cinco |
| Larga · Fish | Tauri | Actual | 1,38 s | 1,71 s | Cinco |
| Larga · Fish | Tauri | Live 3 | — | — | Comentario lateral |

| Motor | Cortes | Nuevo turno aceptado | Respuesta correcta | Mediana del corte en casos que cortaron |
| --- | ---: | ---: | ---: | ---: |
| Actual | 7/8 | 5/8 | 5/8 | 1,33 s |
| Live 3 | 2/8 | 2/8 | 1/8 | 3,84 s |

Los dos cortes de Live 3 llegaron después del final de la segunda frase. En GPUI, Fish emitió el primer `reply.interrupted` a los 2,96 y 4,66 s. El monitor quedó en silencio aproximadamente 31 y 29 ms después de esos avisos. La espera grande ya había transcurrido cuando Velt recibió la orden. Ese intervalo incluye el audio enviado, su procesamiento, la decisión de turno y el transporte. Estas medidas no separan esas cuatro contribuciones.

En esas dos respuestas, `reply.done` informó 64 y 84 caracteres oídos. Se verificó en el panel que la primera respuesta quedaba recortada y marcada como detenida. Fish distingue alineación y estimación. Esta cifra representa la evaluación del servicio, no una medición del oído del usuario. En el programa se respeta un turno `aside` sin cancelar. La [guía de interrupciones](https://docs.fish.audio/features/duplex-api) distingue esos comentarios de una intervención que toma la palabra. La prueba confirma que la intención del guion y esa clasificación pueden discrepar. [VEL-7](https://arz.youtrack.cloud/issue/VEL-7) sigue abierto.

## Costos comparables

Con las [tarifas de Fish Audio](https://docs.fish.audio/developer-guide/models-pricing/pricing-and-rate-limits) del 29 de diciembre de 2026 y las respuestas reales de OpenRouter, una llamada que produjo «Azul.» da los siguientes importes. La sesión se mantuvo abierta unos 9,45 s en los dos motores para obtener diez segundos facturables. Las 16 llamadas tuvieron 267 tokens de entrada, 3 de salida y un recibo de OpenRouter cada una.

| Motor | Reconocimiento USD | Síntesis USD | Dúplex USD | Texto USD | Total por llamada USD |
| --- | ---: | ---: | ---: | ---: | ---: |
| Actual | 0,00033333 | 0,00007500 | — | 0,00004185 | **0,00045018** |
| Live 3 | Incluido | Incluido | 0,00277778 | 0,00004185 | **0,00281963** |

El motor actual de esta prueba usa `transcribe-stream-2` a 0,12 USD por hora de sesión y `s3-pro` a 15 USD por millón de bytes UTF-8. Live 3 cuesta 1 USD por hora de sesión, con silencio y pausas incluidos. Se redondea hacia arriba el total de segundos de cada sesión. En el reconocimiento continuo de la ruta actual cuenta el mayor valor entre la conexión y el audio enviado. OpenRouter se factura aparte en ambas alternativas. El costo de texto procede de [`usage.cost` en el flujo real](https://openrouter.ai/blog/tutorials/llm-cost-per-customer/).

Por minuto conectado, el costo de voz es aproximadamente **0,002 USD + 0,000015 USD por byte** con el motor actual y **0,01667 USD** con Live 3. Con el mismo uso de OpenRouter, el punto de equilibrio es aproximadamente **978 bytes hablados por minuto de llamada**. Con la tarifa anunciada de 0,26 USD/h de reconocimiento a partir del 1 de enero de 2027 a las 08:00 UTC, bajaría a **822 bytes/min**. No se cuenta dos veces el audio del agente en Live 3.

### Contraste con el consumo del proveedor

Se consultó el [informe diario de Fish](https://docs.fish.audio/api-reference/endpoint/billing/get-billing-usage) y se esperó a que aparecieran los cargos. La primera tanda de 37 llamadas incluye el piloto de Tauri, las 16 cortas, las 16 de interrupción y las 4 largas. Se observaron los siguientes importes del período. El informe agrupa las claves del equipo por día UTC. No identifica cada llamada ni equivale al saldo debitado después de créditos.

| Servicio | Velt o generador de entrada | Contador de Fish | Costo medido USD |
| --- | ---: | ---: | ---: |
| Transcribe Stream 2 | 289 s | 289 s | 0,00963333 |
| S3 Pro | 3.357 bytes de respuestas y 380 de entrada | 3.737 bytes | 0,05605500 |
| Live 3 | 396 s | 399 s | 0,11083023 |

La diferencia de tres segundos en Live 3 no se repartió entre clientes. La primera consulta filtraba por modelo y en las siguientes se reconoció también el producto y el SKU de Duplex. Hubo una negociación de prueba previa y los instantes de apertura y cierre del servidor pueden diferir de los del cliente. Las comparaciones por llamada usan los tiempos locales y la tarifa. El total de voz de la tabla es 0,176519 USD, incluidos 0,00570 USD del generador de la segunda intervención. **OpenRouter devolvió 44 recibos para 46 consultas**, por 0,00282375 USD en total. Quedan dos consultas descartadas sin costo conocido. Las llamadas que no recibieron un segundo turno incluyen la espera del observador. No se extrapola su costo nominal a una conversación normal.

### Costo por cliente de los 36 ensayos comparables

Cada combinación tuvo nueve llamadas, con cuatro preguntas breves, cuatro interrupciones y una explicación. Quedan fuera el piloto y la voz que generó las interrupciones. Se suman la estimación de Fish por llamada y los recibos disponibles del modelo. Los tiempos de espera tras una interrupción perdida influyen en la duración de las sesiones.

| Cliente | Motor | Segundos | Voz USD | OpenRouter USD | Suma USD |
| --- | --- | ---: | ---: | ---: | ---: |
| GPUI | Actual | 142 | 0,030698 | 0,000763 | 0,031461 |
| GPUI | Live 3 | 186 | 0,051667 | 0,000717 | 0,052384 |
| Tauri | Actual | 147 | 0,029290 | 0,000700 | 0,029990 + 1 consulta sin recibo |
| Tauri | Live 3 | 200 | 0,055556 | 0,000602 | 0,056158 + 1 consulta sin recibo |

### Consumo de toda la evaluación

En los **63 intentos** se observaron 62 aperturas de sesión de voz y 61 cierres normales verificados. El recuento incluye las 37 primeras llamadas, 16 de política de síntesis, 8 controles completos y los 2 intentos incompletos descritos abajo. Las negociaciones iniciales para elegir una voz compatible se trataron aparte.

El último contraste con el contador de Fish mostró 289 s de reconocimiento, 3.773 bytes en S3 Pro y 663 s del producto Duplex. El consumo valorado de Fish sumó **0,25038984 USD**, incluidos 416 bytes para generar la entrada de prueba, equivalentes a 0,00624 USD. OpenRouter informó **0,00396675 USD** en 69 de las 71 solicitudes iniciadas. El subtotal observado fue **0,25436 USD**. Los otros dos importes son desconocidos. No se asignó un costo nulo a las solicitudes descartadas ni se imputó una factura individual a partir del contador global.

## Experimento separado con síntesis retenida

La vía que queda en Velt puede adelantar la consulta de texto, pero solo envía a síntesis respuestas de preguntas confirmadas. Para medir la posibilidad adicional de Live 3 se hicieron **otras 16 llamadas breves**, con alternancia de cliente y política en cuatro rondas. En una copia privada se permitió leer el texto completo de OpenRouter y enviar la respuesta corta con `for: eager_id` en el primer `reply.text`. Fish podía prepararla y retenerla antes de aprobar el turno. Se mantuvo una sola consulta al modelo y se comprobó la coincidencia del texto al confirmarse. La variante excluyó herramientas, acciones y búsquedas antes de la aprobación.

| Cliente | Variante de Live 3 | Ronda 1 | Ronda 2 | Ronda 3 | Ronda 4 | Mediana total | Desde confirmación |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| GPUI | Síntesis tras confirmar | 2.187 | 3.220 | 3.246 | 2.353 | 2.786 | 774 |
| GPUI | Permitir síntesis retenida | 2.105 | 2.978 | 2.187 | 2.493 | 2.340 | 662 |
| Tauri | Síntesis tras confirmar | 2.158 | 2.035 | 2.094 | 3.134 | 2.126 | 690 |
| Tauri | Permitir síntesis retenida | 2.945 | 2.341 | 2.090 | 2.040 | 2.215 | 548 |

Valores en ms. En 5 de los 8 intentos con retención hubo texto antes de la confirmación, con anticipaciones locales de 80, 98, 190, 847 y 1.044 ms. En los otros 3, la respuesta se envió después. El campo `lead_ms` del servicio mide la ventana de anticipo y no basta para cuantificar la mejora acústica. No hubo sonido de respuesta antes de confirmar. Cada llamada consumió diez segundos estimados y una respuesta de tres tokens.

La espera mediana **desde la confirmación** bajó 111 ms en GPUI y 142 ms en Tauri. La mediana **total** bajó 446 ms en GPUI y subió 89 ms en Tauri. En GPUI la confirmación ya llegaba unos 439 ms antes en la serie con retención. No se pueden sumar ni restar medianas de etapas para atribuir la diferencia total. Esta variante de laboratorio esperó la respuesta completa del modelo y solo se evaluó con una palabra. Se mantiene fuera del motor distribuible por la variabilidad del resultado y para conservar la validación de texto, permisos, estado y herramientas antes de enviar la respuesta a Fish.

## Controles de la versión entregada

- **Pulsar para hablar.** Se mantuvo Espacio durante la pregunta. Live 3 emitió un aviso anticipado, pero la consulta al modelo empezó con la confirmación. «Azul» sonó a los 3,267 s en GPUI y a los 3,060 s en Tauri. La pulsación controla el envío de voz. Live 3 decide el final de la intervención.
- **Silencio.** Se silenció la llamada, se pronunció la pregunta completa, se dejó una pausa y se reactivó el micrófono para repetirla. No hubo turno, consulta ni respuesta a la primera frase en ninguno de los clientes. Tras reactivar, ambos contestaron «Azul».
- **Interrumpir con el botón.** En la vista de transcripción se pulsó el botón durante la explicación. La orden de vaciar la reproducción llegó 0,36 ms después de soltarlo en GPUI y 2,34 ms en Tauri. Son tiempos internos. El último bloque audible ya había caído en una pausa y no se puede estimar la latencia acústica del botón con esos dos clics. El recibo de Fish conservó 15 y 24 caracteres, respectivamente. El historial visible quedó recortado y el contexto para el siguiente turno contenía una respuesta de esa misma longitud. Ambos clientes contestaron «Azul» a continuación.
- **Colgar por voz.** Con «Cuelga la llamada» generada por Fish en directo, la sesión se cerró en ambos clientes sin consultar al modelo ni producir una despedida. En un intento previo de GPUI, el monitor no detectó la apertura del micrófono en 13 s y no hubo confirmación de sesión. En otro intento, Tauri con eSpeak NG en español latinoamericano a 125 palabras/min generó una respuesta y siguió abierto tras 9 s. La sesión privada se terminó al vencer el plazo. El texto exacto reconocido en ese control no quedó registrado. Se conservaron ambos intentos incompletos por separado.
- **Preferencias.** Los dos ejecutables de lanzamiento sin instrumentar guardaron `live3` desde la pantalla de voz, bajo directorios temporales independientes. Se verificó la reapertura, la vuelta al motor previo y la conservación de la voz de lectura en una prueba de configuración con un almacén de credenciales en memoria.

## Implementación compartida

El [servicio de llamadas](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/mod.rs) escoge la ruta al conectar. Cada llamada abre un único motor. El perfil de chat, la captura, la reproducción, el medidor, la cancelación de eco y los controles siguen siendo comunes a GPUI y Tauri.

- **Motor actual.** `transcribe-stream-2` reconoce la entrada, OpenRouter genera el texto y `s3-pro` produce la salida con el ajuste equilibrado. Se mantienen las [tres optimizaciones de VEL-6](OPTIMIZACION_LLAMADAS.md).
- **Live 3.** El [cliente de Converse](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/duplex.rs) abre `wss://api.fish.audio/v1/duplex/converse` con la credencial de Fish de Velt. El micrófono se abre después de `session.started`. La negociación de prueba devolvió PCM mono de 16 kHz en ambas direcciones, 4.096 bytes máximos por texto y un máximo de 1.800 s por sesión. El [reproductor](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/duplex/playback.rs) adapta el audio al dispositivo y a la referencia de eco de 24 kHz con Sonora. Se admite también la salida directa a 24 kHz.
- **Envío y privacidad.** El [escritor del WebSocket](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/duplex/transport.rs) conserva el reloj de audio mediante tramas de 40 ms independientes del modelo y del altavoz. En manos libres, Live 3 recibe audio continuo procesado localmente, incluidos intervalos sin habla. En silencio o cuando se bloquea la entrada, el escritor puede completar el flujo con ceros. El tiempo conectado sigue contando. La [guía de Duplex](https://docs.fish.audio/features/duplex-api) distingue la reducción de ruido de la cancelación de eco. Se dejó la primera en el dispositivo y se mantuvo AEC3. La voz de lectura y el dictado no pasan por el nuevo motor.
- **Predicción.** El [coordinador de Live 3](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/duplex.rs) descarta la preparación ante reanudación, cambio de modo, silencio, cierre, interrupción o vencimiento. Solo reutiliza el anticipo si coinciden el turno, el identificador aprobado y el texto. El motor compartido revalida perfil, credencial, historial y herramientas. Si el aviso de la siguiente intervención llega entre el corte y el recibo definitivo, espera al recibo antes de preparar la siguiente consulta. Se conserva el límite de dos intentos anticipados.
- **Interrupción.** Se pidió la frecuencia mínima de vocalizaciones autónomas y se reproduce solo el audio de respuestas explícitas de Velt. La detección de sonido por sí sola puede corresponder a ruido. El primer aviso de interrupción de la respuesta vigente vacía la reproducción local. El recibo final reemplaza el texto generado por [el texto declarado como oído](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/runner.rs) en el contexto. Una confirmación tardía de otro turno no puede modificar la conversación nueva. El botón y el modo de pulsar para hablar pueden cancelar la respuesta de forma explícita.
- **Configuración.** El motor se guarda como `call_engine` en el nivel superior del archivo de preferencias. El lector antiguo tolera nuevos campos en ese nivel y tiene un esquema estricto dentro de `audio`. Si falta, se usa la ruta actual. El ajuste no modifica las claves. No hay reintentos automáticos en otra ruta que pudieran duplicar la facturación.

Al contrastar el protocolo se revisaron la [referencia de Converse](https://docs.fish.audio/api-reference/endpoint/websocket/duplex-api-converse), el [agente de ejemplo de Fish](https://github.com/fishaudio/duplex-api-starter) y el [cliente oficial en Go](https://github.com/fishaudio/fish-audio-go/blob/main/duplex.go). El patrón útil para Velt es separar el reloj del audio del trabajo del modelo, acotar los comandos pendientes y relacionar cada respuesta con su recibo. Recuperar automáticamente una frase interrumpida por un comentario lateral requeriría distinguir una revocación de una interrupción intencionada. Se conserva el control explícito del usuario.

## Método y alcance

Se usó Ubuntu 26.04.1 x86-64 con GNOME Wayland y PipeWire. Se compilaron los dos clientes en modo `release` con Rust 1.101 y las dependencias bloqueadas. Las dos rutas de la comparación principal se seleccionaron mediante preferencias en los mismos ejecutables de prueba de cada cliente. Cada intento inició un proceso y un chat nuevos. Se usaron directorios XDG temporales, un escritorio privado y dos dispositivos virtuales distintos. No se utilizó el micrófono físico.

La medición se basó en [el comparador de Linux](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/compare-linux.py) y [los servicios del escritorio de prueba](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/scripts/desktop_services.py). En copias privadas se añadieron marcas de tiempo y se pasó la clave de prueba de OpenRouter por la entrada del proceso para el perfil de sesión. La clave de Fish se leyó con el almacén nativo de Velt y un proxy del llavero limitado a lectura. El origen de voz se generó en directo en cada intento. Las llamadas atravesaron los clientes de Velt y los servicios reales de Fish y OpenRouter, sin respuestas interceptadas o reutilizadas. La instrumentación, la variante de síntesis retenida y el generador de entrada no forman parte de los ejecutables de uso habitual.

Se leyeron dos monitores de PipeWire en bloques de 10 ms, a 24 kHz mono. Se exigieron dos bloques consecutivos por encima de −46 dBFS de nivel eficaz. La diferencia máxima entre reloj de pared y monotónico en la serie de 16 preguntas cortas fue de 4 µs. El resultado mide hasta el monitor de salida. No incluye la propagación en una habitación, un auricular Bluetooth o la percepción de una persona. Tampoco puntúa el acento, la inteligibilidad ni la naturalidad. Un resultado correcto de interrupción requiere el turno aceptado, la respuesta de texto esperada y actividad acústica nueva.

### Orden de la serie principal

| Ronda | Primera llamada | Segunda | Tercera | Cuarta |
| --- | --- | --- | --- | --- |
| 1 | GPUI actual | GPUI Live 3 | Tauri Live 3 | Tauri actual |
| 2 | GPUI Live 3 | Tauri actual | GPUI actual | Tauri Live 3 |
| 3 | Tauri actual | Tauri Live 3 | GPUI Live 3 | GPUI actual |
| 4 | Tauri Live 3 | GPUI actual | Tauri actual | GPUI Live 3 |

La serie principal se ejecutó antes de añadir la identificación del motor activo en el panel, evitar vaciados de audio redundantes y conservar el aviso anticipado que llega durante un corte. La serie posterior de Live 3 incluyó esos cambios, ocho controles normales intercalados con ocho ensayos de síntesis retenida y, después, los controles de operación. Las cifras de las dos series se presentan separadas.

### Validación

- `bash scripts/check.sh` pasó con 162 pruebas, verificación de tipos, compilación web y control de la política de contenido. Se aprobaron 2 pruebas más en `native` y se ejecutaron por separado las 2 pruebas opcionales de dispositivos de audio y llavero en servicios privados. Las pruebas unitarias de contrato aíslan las dependencias de red. Cuatro evaluaciones opcionales antiguas de proveedores no se ejecutaron con ese comando. Las llamadas de este informe se hicieron por separado en las dos aplicaciones.
- Clippy pasó con advertencias tratadas como errores en el espacio de trabajo y en `native`. Pasaron `git diff --check` y el control de formato de `native`. El control de formato global aún indica diferencias previas. Al comparar el formateador antes y después, las 17 diferencias restantes en archivos Rust editados ya existían.
- El archivo de mediciones contiene `llamadas.csv`, `interrupciones.csv`, `eventos.csv`, `consumo_fish.csv`, definiciones, un verificador sin red y capturas de los perfiles de prueba. Los eventos usan tiempos relativos. Se excluyen claves, referencias del llavero, identificadores de sesión de proveedores y audio.

## Archivos modificados

- [`crates/velt-core/src/audio/fish/duplex.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/duplex.rs)
- [`crates/velt-core/src/audio/fish/mod.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/mod.rs)
- [`crates/velt-core/src/audio/mod.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/mod.rs)
- [`crates/velt-core/src/audio/settings.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/settings.rs)
- [`crates/velt-core/src/audio/types.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/types.rs)
- [`crates/velt-core/src/config/schema.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/config/schema.rs)
- [`crates/velt-core/src/config/store.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/config/store.rs)
- [`crates/velt-core/src/session/runner.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/runner.rs)
- [`crates/velt-core/src/session/tests.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/tests.rs)
- [`crates/velt-core/tests/audio.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/tests/audio.rs)
- [`crates/velt-desktop/Cargo.toml`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/Cargo.toml)
- [`crates/velt-desktop/src/audio/call/dsp.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/dsp.rs)
- [`crates/velt-desktop/src/audio/call/duplex/playback.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/duplex/playback.rs)
- [`crates/velt-desktop/src/audio/call/duplex/reply.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/duplex/reply.rs)
- [`crates/velt-desktop/src/audio/call/duplex/transport.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/duplex/transport.rs)
- [`crates/velt-desktop/src/audio/call/duplex.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/duplex.rs)
- [`crates/velt-desktop/src/audio/call/mod.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/mod.rs)
- [`crates/velt-desktop/src/audio/call/orchestrator.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/orchestrator.rs)
- [`crates/velt-desktop/src/audio/mod.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/mod.rs)
- [`crates/velt-desktop/src/audio/read_aloud.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/read_aloud.rs)
- [`crates/velt-desktop/src/audio/state.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/state.rs)
- [`ui/features/voice/chrome.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/voice/chrome.ts)
- [`ui/settings/tabs/voice.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/settings/tabs/voice.ts)
- [`ui/types.ts`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/types.ts)
- [`native/src/panel/settings/audio.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/settings/audio.rs)
- [`native/src/panel/voice.rs`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/voice.rs)
- [`locales/en.json`](../../locales/en.json)
- [`locales/es.json`](../../locales/es.json)
- [`Cargo.lock`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/Cargo.lock)
- [`native/Cargo.lock`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/Cargo.lock)
- [`docs/281226_interfaz_nativa_velt/OPTIMIZACION_LLAMADAS.md`](../../docs/281226_interfaz_nativa_velt/OPTIMIZACION_LLAMADAS.md)
- [`docs/281226_interfaz_nativa_velt/VOZ.md`](../../docs/281226_interfaz_nativa_velt/VOZ.md)
- [`docs/281226_interfaz_nativa_velt/LIVE3.md`](../../docs/281226_interfaz_nativa_velt/LIVE3.md)
