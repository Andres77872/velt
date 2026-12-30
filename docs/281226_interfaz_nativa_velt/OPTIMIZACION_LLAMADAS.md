# Llamadas de Velt con menos espera

> **Registro histórico.** Esta etapa documenta las dos interfaces que se compararon. La [migración a GPUI](MIGRACION_GPUI.md) recoge el estado actual de la aplicación, los instaladores y las verificaciones.

[VEL-6](https://arz.youtrack.cloud/issue/VEL-6) · 29 de diciembre de 2026 · Linux · [Diagnóstico previo](VOZ.md#latencia-en-llamada-por-etapas)

[Evaluación posterior de Fish Duplex Live 3 con OpenRouter en GPUI y Tauri](LIVE3.md)

**La mediana del tiempo hasta oír «Azul» bajó un 42,5 % en GPUI y un 43,4 % en Tauri.** Las cuatro repeticiones de cada cliente mejoraron. Después de optimizar, las medianas de ambos quedaron a 16 ms de distancia. El cliente más rápido cambió entre rondas. Esta muestra no permite recomendar uno por latencia de voz.

[Resultados](#resultados-de-las-16-llamadas-breves) · [Respuestas largas y controles](#respuesta-larga-y-controles) · [Arquitectura](#decisión-de-arquitectura) · [Auditoría](#auditoría-de-alternativas) · [Método](#método) · [Archivos](#archivos-modificados)

## Resultados de las 16 llamadas breves

Cada ensayo comienza con el último sonido de la pregunta y termina con la primera señal de voz en la salida de PipeWire. Cada celda muestra milisegundos. El tiempo de apertura del micrófono queda fuera. Las diferencias porcentuales se calculan sobre los valores sin redondear.

| Cliente | Motor | Ronda 1 | Ronda 2 | Ronda 3 | Ronda 4 | Mediana |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| GPUI | Anterior | 4.708 | 3.156 | 3.198 | 3.491 | 3.345 |
| GPUI | Optimizado | 1.999 | 1.961 | 1.882 | 1.705 | **1.921** |
| Tauri | Anterior | 3.118 | 3.561 | 4.489 | 3.177 | 3.369 |
| Tauri | Optimizado | 2.696 | 1.898 | 1.742 | 1.912 | **1.905** |

La pregunta fue «Responde solamente con la palabra azul». En las 16 ejecuciones se verificaron la misma transcripción y la misma respuesta «Azul.» en pantalla, una petición al modelo, una conexión de síntesis y señal audible. El reconocimiento de voz de Fish Audio confirmó el turno después de emitir el aviso provisional en los 16 ensayos. En los ocho optimizados ya se había completado la conexión de síntesis al confirmar el turno. Velt esperó la confirmación antes de procesar el texto de respuesta y de enviarlo a la voz.

### Dónde se ganó tiempo

| Intervalo mediano en ms | GPUI anterior | GPUI optimizado | Tauri anterior | Tauri optimizado |
| --- | ---: | ---: | ---: | ---: |
| Fin de la pregunta → confirmación de Fish | 1.441 | 1.431 | 1.470 | 1.533 |
| Confirmación → primer texto entregado al coordinador | 909 | 80 | 1.100 | 69 |
| Duración de la apertura del WebSocket de síntesis | 447 | 451 | 391 | 373 |
| Envío del texto → primer bloque de audio de Fish | 285 | 290 | 277 | 273 |
| Primer bloque → sonido en el monitor local | 22 | 14 | 16 | 22 |
| **Confirmación → primer sonido** | **1.903** | **485** | **1.891** | **372** |

Las filas se solapan. Sumar sus medianas produciría una cifra incorrecta. Con el motor anterior la consulta y la conexión de síntesis se iniciaban una después de otra. Con el nuevo, ambas comenzaron entre 747 y 1.758 ms antes de confirmar la transcripción. El tiempo de apertura del WebSocket sigue existiendo, pero transcurrió durante la escucha. Una respuesta que ya llegó al cliente puede esperar en el transporte hasta que se confirme la pregunta. Por eso el primer texto entregado al coordinador mide espera restante y no velocidad bruta del modelo.

En la primera ronda de Tauri, por ejemplo, Fish confirmó la pregunta a los 2.393 ms. La conexión de síntesis ya estaba lista a los 1.039 ms. Velt envió el texto a los 2.394 ms y se oyó la respuesta a los 2.696 ms. La principal espera restante es el cierre de turno. Ocupó entre el 72 % y el 89 % del total en las ocho llamadas breves optimizadas.

Se comparó con una copia del motor inmediatamente anterior en el mismo equipo y durante la misma sesión de trabajo. Las medianas de [la prueba del día 28](VOZ.md) proceden de otra serie. La variación del tiempo de reconocimiento y de los proveedores afecta a cada comparación. Por ejemplo, el modelo tardó más de 2,5 s en entregar el primer texto de GPUI anterior en la ronda 1. Se conservaron todas las muestras. Con cuatro observaciones por combinación no se estima el percentil 95 ni se afirma que el porcentaje obtenido se mantenga en otra red.

## Respuesta larga y controles

### Cuándo empieza la primera oración

Se solicitó «Empieza diciendo de acuerdo. Después explica en tres frases por qué el cielo es azul». Las cuatro respuestas empezaron con «De acuerdo.» y variaron en longitud. Los cuatro turnos se cerraron sin aviso anticipado. Esto permite observar la apertura de la conexión en paralelo y la entrega de la primera frase sin el anticipo del modelo.

| Cliente | Motor | Primer texto → primer fragmento listo | Fin de pregunta → primer sonido | Primer sonido frente al fin del texto |
| --- | --- | ---: | ---: | ---: |
| GPUI | Anterior | 509,5 ms | 4,339 s | 260 ms antes |
| GPUI | Optimizado | <1 ms | 3,368 s | 1.193 ms antes |
| Tauri | Anterior | 411 ms | 4,361 s | 70 ms después |
| Tauri | Optimizado | <1 ms | 3,283 s | 1.073 ms antes |

El primer fragmento optimizado tenía 12 caracteres incluido el espacio final. En GPUI y Tauri se pidió síntesis inmediata al recibir ese fragmento. El primer fragmento anterior tenía 82 y 98 caracteres respectivamente. En la versión anterior de GPUI se envió primero una cláusula sin forzar audio. Los resultados son controles individuales, no una estimación de la reducción media para respuestas largas. La muestra de GPUI anterior se tomó antes de implementar el filtro y se usó como fuente del caso unitario.

### Controles de la ruta de voz

- **Duración mostrada en el chat.** En Tauri optimizado se observó «Trabajó durante 0,0 s» si la respuesta estaba disponible al confirmarse la frase. El [contador de la interfaz](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/features/feed.ts#L163) mide desde el inicio del primer paso. Se corrigió la hora de inicio en el motor compartido para incluir la petición anticipada que se acabó utilizando. En un control posterior, la petición salió a los 516 ms y la respuesta de texto terminó a los 1.428 ms. La interfaz indicó 0,9 s, coherente con los 912 ms de trabajo. La respuesta de voz empezó a los 1.711 ms.
- **Pulsar para hablar.** En dos llamadas adicionales, una por cliente, el botón se activó con Espacio y se soltó al terminar el generador. Ninguna recibió aviso anticipado. La petición del modelo y la apertura del WebSocket empezaron después de la confirmación y con menos de 1 ms entre ellas. GPUI entregó audio en 2,153 s y Tauri en 2,052 s desde el final de la frase. Ambos respondieron «Azul».
- **Pausa y corrección.** Tras el primer aviso para «Responde solamente con la palabra azul» se generó «Mejor di solamente rojo». En la primera versión optimizada se descartó la predicción al recibir `TurnResumed` y se esperó la confirmación. La segunda predicción ya estaba disponible más de 1,75 s antes de esa confirmación. Por eso se autorizó un segundo intento tras una reanudación explícita. En estas pruebas cada cliente envió en total dos peticiones al modelo por llamada, incluida la cancelada, y solo una respuesta a síntesis. La primera consulta se descartó antes de recibir sus cabeceras. No se publicó una respuesta separada para la pregunta inicial.

| Cliente y límite | Cierre del turno | Espera restante | Total | Texto que mostró Velt |
| --- | ---: | ---: | ---: | --- |
| GPUI, un anticipo | 2.337 ms | 1.251 ms | 3.588 ms | «Roto.» |
| GPUI, dos anticipos | 2.346 ms | 293 ms | 2.638 ms | «Azul.» |
| Tauri, un anticipo | 2.374 ms | 1.224 ms | 3.598 ms | «Roto.» |
| Tauri, dos anticipos | 1.403 ms | 567 ms | 1.970 ms | «Roto.» |

Los tiempos se cuentan desde el final de la segunda frase. En tres casos Fish transcribió «roto» y el modelo devolvió esa palabra. En GPUI con dos anticipos la transcripción incluía «rojo» y la respuesta fue «Azul». Se distinguió la cancelación de una consulta del resultado lingüístico de la segunda. La pregunta acumulaba dos instrucciones contradictorias. Este control ilustra el coste del anticipo y no acredita precisión semántica.

Para aislar la decisión del modelo se enviaron dos consultas directas adicionales a OpenRouter con Velt, sin anticipo y sin audio. Ambas contenían exactamente «Responde solamente con la palabra azul. Mejor di solamente rojo.» y usaron las mismas instrucciones de voz. Las respuestas fueron «Azul» y «Rojo». No se puede concluir que se reutilizara una respuesta obsoleta por el mero hecho de haber recibido «Azul».

En un segundo guion, «Repite solamente el último color que diga. Azul» seguido de «Y ahora verde», los dos clientes cancelaron el primer intento y respondieron solo «Verde». Se comprobó en las copias de prueba que la consulta utilizada incluía los dos colores. GPUI recibió otro aviso provisional y produjo sonido a los 2,100 s desde la última frase. Tauri no recibió el segundo aviso y esperó a la confirmación. Produjo sonido a los 3,627 s. Las medidas no son directamente comparables por esa diferencia en la detección de turnos.

### Interrumpir una respuesta en curso

Esta prueba se distingue de corregir una pregunta antes de que Velt conteste. Se pidió una explicación sobre las cuatro estaciones. Medio segundo después del primer sonido del agente se inició la generación de la segunda intervención. La entrada y la salida eran independientes.

| Intervención durante la reproducción | GPUI | Tauri |
| --- | --- | --- |
| «Detente y di solamente verde», eSpeak, motor anterior | Sin segundo turno | Sin segundo turno |
| Misma frase, eSpeak, motor nuevo | Se aceptó otro turno con una transcripción distinta | Sin segundo turno |
| Misma frase, eSpeak, motor nuevo y sin procesamiento de eco | Otro turno con una transcripción distinta | Sin segundo turno |
| Misma frase, sintetizada por Fish, motor nuevo | Sin segundo turno | Sin segundo turno |
| «Perdona, te interrumpo para preguntar cuánto suman dos más tres», eSpeak, motor nuevo | Respondió «cinco» | Respondió «cinco» |

En el último control, la salida de la primera respuesta cesó unos 1,78 s después de comenzar la interrupción en GPUI y 1,36 s en Tauri. Faltaron palabras al principio de la transcripción de la interrupción, pero se conservó la pregunta. El sonido de la segunda respuesta llegó 2,61 y 2,67 s después de terminar de hablar respectivamente. No se modificó la detección local de interrupciones ni se forzó la aceptación de un turno que el servicio no clasificara como del usuario. La limitación se reprodujo también con el motor anterior y se documentó en [VEL-7](https://arz.youtrack.cloud/issue/VEL-7). No se ha aislado cuánto corresponde al procesamiento local, al timbre sintético o a la clasificación remota.

### Colgar por voz

Se hicieron seis controles con eSpeak. «Cuelga la llamada», «Termina la llamada» y «Finaliza la llamada» no cerraron la sesión en esos controles. En los que se pudo revisar el texto aparecieron transcripciones distintas, incluso en otro idioma. Se conservó la exigencia de una orden completa para evitar cierres involuntarios. Con «Cuelga la llamada» sintetizado en directo por Fish y enviado al micrófono virtual, ambos clientes recibieron aviso provisional, esperaron la confirmación y liberaron los flujos sin iniciar una consulta al modelo, conexión de síntesis de respuesta ni reproducción. La generación de la entrada es una petición aparte.

Como investigación posterior, la [configuración de Fish ASR](https://docs.fish.audio/api-reference/endpoint/websocket/asr-realtime) permite indicar un idioma esperado con `language_hints`. El [configurador actual de la llamada](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/asr_ws.rs#L103) deja la detección automática. El idioma del dictado por lotes no se aplicó a las llamadas. Conviene comparar la detección automática y el idioma explícito con hablantes reales y cambios de idioma antes de modificar esa preferencia.

## Decisión de arquitectura

Se conserva la captura y reproducción simultánea de Velt. El procesamiento local de audio sigue con cancelación de eco, detección de actividad, cola de reproducción y corte por interrupción. Rust y Tokio coordinan dos WebSockets de Fish Audio y la petición HTTP al perfil de conversación. Tanto [GPUI](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/native/src/panel/voice.rs) como [Tauri](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/audio.rs) siguen entrando por [el mismo servicio](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/mod.rs).

1. **Preparar el transporte de voz.** [La conexión de Fish](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/tts_ws.rs) hace el intercambio inicial del WebSocket en paralelo con la consulta al modelo. El primer mensaje de síntesis se envía al disponer de texto autorizado. Se leen entonces la voz y la velocidad vigentes. Una conexión sin reclamar caduca tras 5 s de inactividad. Al cambiar de modelo o encontrar un socket cerrado antes de empezar, se abre otro. Una vez enviado el texto, el motor evita repetirlo.
2. **Preparar la respuesta sin publicarla.** El [coordinador](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/orchestrator.rs) solo anticipa una respuesta al recibir `EagerEndOfTurn`. Si el usuario retoma la palabra y llega un nuevo aviso de Fish, permite un segundo intento. Cuando ambos se descartan aún puede ser necesaria una consulta definitiva. [La sesión](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/preflight.rs) envía la solicitud y espera la confirmación antes de [procesar la respuesta](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/provider/mod.rs). Descarta la preparación al reanudarse la voz, cambiar el modo, interrumpir, colgar o agotarse 5 s. Solo reutiliza la respuesta para el mismo texto, chat, perfil, credencial, herramientas y configuración expresiva.
3. **Pronunciar antes la primera oración.** El [filtro](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/filter.rs) puede emitir una oración inicial a partir de 6 caracteres, en lugar de 20. Requiere el límite de frase, por ejemplo puntuación seguida de espacio. Las pausas de cláusula a partir de 40 caracteres permiten enviar texto a Fish sin obligar a cortar la prosodia. Hasta el primer envío que fuerza audio se sigue buscando el límite inicial corto. Después se mantiene la agrupación de 48 caracteres. Las citas, los bloques de código y las etiquetas de Fish siguen pasando por el filtro. Una palabra sin contexto suficiente se resuelve al terminar el flujo.

### Coste, privacidad y acciones

El anticipo puede enviar al proveedor del perfil una frase que el hablante acaba corrigiendo, junto con el historial que utilizaría la consulta. Cancelar la solicitud local no garantiza que el proveedor deje de generar ni que anule el cobro. El cliente limita los intentos y no inicia la consulta anticipada con adjuntos pendientes, herramientas de búsqueda alojadas por el proveedor, comandos de colgar o turnos sin contenido. En esos casos se mantiene la validación ordinaria del turno. Los controles locales de búsqueda y despedida permanecen detrás de la confirmación. No se registra texto provisional en el historial de Velt. Pulsar para hablar evita enviar una pregunta anticipada.

## Auditoría de alternativas

| Referencia | Qué aporta al diseño de Velt | Decisión |
| --- | --- | --- |
| [Fish Audio ASR en tiempo real](https://docs.fish.audio/api-reference/endpoint/websocket/asr-realtime) | Distingue borradores, aviso anticipado, reanudación y confirmación. Un aviso es revocable y puede faltar. | Usar el aviso para preparar. Conservar la confirmación como autorización para hablar y actuar. |
| [LiveKit Agents](https://docs.livekit.io/agents/multimodality/audio/) y [su código](https://github.com/livekit/agents/blob/main/livekit-agents/livekit/agents/voice/agent_activity.py#L3151-L3159) | Comprueba transcripción, contexto y herramientas antes de reutilizar la generación. Distingue la generación de texto de la síntesis especulativa. | Revalidar el contexto y limitar los intentos. Evitar sintetizar una respuesta provisional para reducir gasto y audio obsoleto. |
| [Pipecat](https://docs.pipecat.ai/pipecat/learn/text-to-speech) y [su agregador](https://github.com/pipecat-ai/pipecat/blob/main/src/pipecat/utils/text/simple_text_aggregator.py#L72-L160) | Agrupa el texto hasta tener una oración y contempla el envío por fragmentos pequeños. La cadencia depende del idioma y la puntuación. | Adelantar el primer límite natural y mantener la limpieza específica de Velt. Seguir evaluando abreviaturas y pausas al hablar otros idiomas. |
| [WebSocket TTS de Fish](https://docs.fish.audio/api-reference/endpoint/websocket/tts-live) | Separa la apertura, la configuración, los textos, la orden de síntesis inmediata y el fin. Permite otra sesión en un socket que terminó correctamente. | Mantener una conexión por generación durante esta comparación. Evaluar la reutilización entre turnos solo después de un cierre limpio, con una única sesión activa y sin audio de otra generación en cola. |
| [Duplex API de Fish](https://docs.fish.audio/features/duplex-api) y [aplicación de referencia](https://github.com/fishaudio/duplex-api-starter) | Live 3 deja el modelo de texto y las herramientas en Velt. En una conexión por llamada integra los turnos, la síntesis y el estado de lo que se llegó a oír. Admite español y referencias de voz compatibles. | Principal alternativa para otra prueba. Requiere audio continuo, incluso durante el silencio, conservar la cancelación de eco local, revisar formatos y reconciliar `heard_text` con la salida real. Cambian el modelo de voz y la facturación por sesión. |
| [Moshi de Kyutai](https://arxiv.org/abs/2410.00037) y [su implementación](https://github.com/kyutai-labs/moshi) | Un modelo de voz a voz genera el audio del agente y modela en paralelo el audio del interlocutor. Puede gestionar solapamientos sin dividir la conversación en los mismos pasos de texto. | Referencia de dúplex nativo. Adoptarlo como motor sustituiría gran parte de la vía actual de modelos y voces. No se comparan sus cifras publicadas con el tiempo acústico de Velt. |

**Prioridades después de esta comparación**

1. Medir interrupciones breves con hablantes reales, ruido y dispositivos físicos. Registrar por turno la salida efectiva, los avisos descartados y las acciones, con identificadores efímeros. La [separación de tiempos de LiveKit](https://docs.livekit.io/reference/agents/session-traces/) sirve de referencia. Acortar el envío de silencio en el [procesamiento local](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/dsp.rs) puede privar al reconocedor del audio necesario para cerrar la frase.
2. Comparar `balanced` con [el modo de latencia baja de Fish](https://docs.fish.audio/features/text-to-speech) manteniendo voz, texto y volumen. Medir el inicio de audio y escuchar la prosodia.
3. Probar Live 3 en una vía separada con el mismo modelo de texto. Medir interrupciones, texto realmente oído, coste por minuto y calidad percibida.

La auditoría es documental para Live 3, Moshi, Pipecat y LiveKit. Las pruebas de Velt conservaron el reconocimiento `transcribe-stream-2`, la síntesis `s3-pro` en modo equilibrado, la velocidad 1 y OpenRouter con `openai/gpt-4o-mini`. No se añadió otro proveedor, servicio de audio ni dependencia al proyecto.

### Interrupciones, latencia y límites de la cascada

Hay cuatro controles que conviene evaluar con los mismos guiones y la misma voz.

- **Separar voz de intención.** El [contrato de Fish](https://docs.fish.audio/api-reference/endpoint/websocket/asr-realtime) distingue comienzo de voz, toma del turno y cierre. El límite de 5 s en modo automático es un mecanismo de respaldo. Cambiar a un corte por silencio fijo podría reducir la espera en preguntas seguidas, pero también separar una oración en dos turnos y perder la señal provisional automática. Medir cortes falsos, omisiones y tiempo acústico antes de cambiar ese ajuste.
- **Interrumpir sin mezclar generaciones.** Velt ya utiliza el eco de referencia de la salida, una generación de reproducción, cancelación y el estado `agent_speaking`. Mantener el corte de audio y el vaciado de la cola en local. Procesar las notificaciones tardías solo para la generación vigente. [LiveKit](https://docs.livekit.io/agents/logic/turns/) distingue interrupción intencional y falsa interrupción. Para conversaciones con ruido importa medir cuántos cortes provoca un asentimiento breve.
- **Distinguir lo generado de lo escuchado.** Si se interrumpe una respuesta, la longitud del texto final no dice cuántas palabras llegaron al oyente. Velt conserva el historial del modelo. Para continuar con precisión habría que asociar el texto al progreso de reproducción, descontar los bloques aún en cola y contrastar con lo efectivamente oído. El protocolo [Duplex de Fish](https://docs.fish.audio/features/duplex-api) diferencia la parte oída de la no oída y si es una estimación.
- **Medir precisión y tiempo juntos.** La configuración de llamada usa reconocimiento en tiempo real y la del dictado usa otro endpoint. Antes de atribuir un error al cliente, comparar el texto reconocido, el de la respuesta y la señal que se oyó. Los avisos de inicio y los borradores sirven para observar el turno. No se deben usar para ejecutar acciones.

## Método

Cada ronda usó un escritorio privado y procesos nuevos de los dos clientes. Se mantuvieron el mismo perfil, voz, cancelación de eco e interrupciones habilitadas. La entrada de la serie principal se generó en directo con eSpeak NG en español a 145 palabras por minuto. En dos controles de cierre se usó español latinoamericano a 125 palabras por minuto. En dos controles de cierre y dos de interrupción se generó una frase en directo con Fish.

Dos monitores independientes de PipeWire midieron la entrada y la salida. No se reprodujeron grabaciones ni se interceptó el tráfico. Las copias temporales añadieron marcas de tiempo y cargaron la clave del modelo solo para la sesión. Los últimos controles marcaron también la presencia de palabras del guion en la petición, sin registrar cabeceras ni cuerpos completos. El cliente resolvió la referencia de Fish de Velt mediante acceso de solo lectura al llavero. El programa de medición no recibió la clave de Fish.

Se usaron Ubuntu 26.04.1 x86-64, GNOME Shell 50.1, Wayland, PipeWire 1.6.2 y Rust 1.101.0. Ambos clientes se compilaron con el perfil `release`. La detección de voz exige dos bloques consecutivos de 10 ms por encima de −46 dBFS, en PCM mono de 16 bits a 24 kHz. La entrega de bloques y el planificador introducen incertidumbre en el instante observado. Se comprobó la deriva del reloj de las marcas respecto del monotónico. La prueba mide lo que llega al monitor privado y no incluye altavoz físico, sala o Bluetooth. Las etapas externas incluyen el transporte y los tiempos internos de los servicios.

| Posición en el escritorio privado | Primera | Segunda | Tercera | Cuarta |
| --- | --- | --- | --- | --- |
| Ronda 1 | Tauri nuevo | GPUI nuevo | GPUI anterior | Tauri anterior |
| Ronda 2 | GPUI nuevo | Tauri anterior | Tauri nuevo | GPUI anterior |
| Ronda 3 | Tauri anterior | GPUI anterior | GPUI nuevo | Tauri nuevo |
| Ronda 4 | GPUI anterior | Tauri nuevo | Tauri anterior | GPUI nuevo |

Cada combinación ocupa una vez cada posición. La mediana de cuatro valores es el promedio de los dos centrales al ordenarlos. Se compara la diferencia de esas medianas frente al motor anterior del mismo cliente. Se revisaron por separado la transcripción, el número de consultas, la apertura de la síntesis, la entrega del primer bloque y el cierre de los flujos. No se mezclaron los controles de pausas, interrupción o respuestas largas con esas medianas.

El criterio de éxito de la consulta anticipada es que haya una sola respuesta publicada para la entrada confirmada y que cualquier decisión de herramienta se tome después de la confirmación. Una corrección puede consumir una consulta extra. Para la voz se exige que ninguna sesión de síntesis reciba texto antes de la confirmación, que el primer fragmento breve se envíe al aparecer un límite natural y que el hablante pueda interrumpir la reproducción.

## Alcance y verificación

- Se iniciaron **49 llamadas**. De ellas, 16 integran la serie de cuatro rondas. Se hicieron además 3 verificaciones breves, 4 pruebas largas, 6 de pausa y corrección, 2 de pulsar para hablar, 10 de interrupción y 8 de cierre por voz. Se verificó la liberación normal de los flujos en 46. En tres controles de Tauri el instrumento agotó el plazo antes de comprobar el cierre y se terminó la sesión privada. Fueron la primera interrupción corta y los dos primeros intentos de colgar con eSpeak. Se conservaron como controles incompletos. La variación máxima entre reloj de pared y monotónico en la serie principal fue de 4 µs.
- Se iniciaron 57 envíos al modelo en las aplicaciones y se recibió audio de 51 síntesis de respuesta. El recuento incluye 37 peticiones anticipadas, de las que 31 se reutilizaron y 6 se descartaron. Aparte hubo dos consultas directas al modelo y cuatro síntesis en vivo para generar la entrada de los controles. Son recuentos del cliente. No se consultó el saldo ni se infiere el importe facturado.
- Las 16 llamadas se midieron con la primera versión de las tres optimizaciones. Después se ajustó el contador de duración y se permitió una nueva predicción tras una reanudación explícita. Esos cambios se probaron fuera de la serie. En una comprobación final adicional con «Azul», GPUI respondió en 1,859 s y Tauri en 2,884 s. En ese turno de Tauri transcurrieron 2,036 s desde el envío al modelo hasta recibir el primer texto, aun con el WebSocket listo. En ambos clientes hubo una única consulta. Se conserva este control separado para no mezclar versiones ni modificar el orden equilibrado.
- Se verificaron las compilaciones normales de GPUI y Tauri sin las marcas temporales. Pasaron 158 pruebas del espacio de trabajo, 2 del cliente nativo y las 2 opcionales de audio y llavero en servicios aislados. Pasaron Clippy con advertencias como errores en ambos espacios, TypeScript, la compilación web y la revisión de CSP. Las pruebas unitarias de sesión reutilizan respuestas HTTP de prueba y un almacén temporal. La prueba del coordinador aísla la interfaz de voz. Las cuatro pruebas opcionales de proveedor del repositorio quedaron desactivadas. Las mediciones de escritorio descritas aquí se ejecutaron con los proveedores reales.
- La comprobación del flujo normal se hizo sobre el monitor de audio y el texto visible. No hay evaluación humana de inteligibilidad o prosodia. Los controles con voz de Fish usaron el mismo timbre configurado en la salida. Estos resultados no caracterizan la voz de una persona ni miden el comportamiento de una habitación con eco.

## Archivos modificados

| Área | Archivos |
| --- | --- |
| Filtro y síntesis de Fish | [filter.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/filter.rs), [fish/mod.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/mod.rs), [fish/tts_ws.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/audio/fish/tts_ws.rs) |
| Consulta del modelo y estado de la conversación | [provider/mod.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/provider/mod.rs), [session/mod.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/mod.rs), [session/preflight.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/preflight.rs), [session/runner.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/runner.rs), [session/tests.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/tests.rs) |
| Llamadas en los dos clientes | [call/orchestrator.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/orchestrator.rs), [call/tts.rs](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/tts.rs) |
| Registro técnico | [VOZ.md](VOZ.md) y este informe, `OPTIMIZACION_LLAMADAS.md` |
