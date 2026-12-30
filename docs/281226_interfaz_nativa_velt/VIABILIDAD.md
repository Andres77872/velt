# Viabilidad de una interfaz nativa en Rust para Velt

> **Registro histórico.** Esta etapa documenta las dos interfaces que se compararon. La [migración a GPUI](MIGRACION_GPUI.md) recoge el estado actual de la aplicación, los instaladores y las verificaciones.

Evaluación del 28 de diciembre de 2026 sobre `7316059`. Se presupone que se mantienen Linux, Windows y macOS, el diseño de Velt y los flujos de teclado y voz.

La [fase de servicios de escritorio](SERVICIOS.md) documenta la implementación actual. La [prueba inicial en Linux](PROTOTIPO.md) documenta el ejecutable GPUI, las diferencias frente a Tauri y las mediciones de las dos versiones.

**Es viable quitar el WebView y escribir la interfaz en Rust.** Probaría GPUI con GPUI Kit en un segundo ejecutable que use el núcleo actual. Mantendría la distribución con Tauri hasta comprobar que la alternativa conserva el comportamiento del panel y la compatibilidad de los paquetes.

Hay dos metas distintas. Una interfaz dibujada en Rust permite conservar la identidad visual de Velt sin ejecutar HTML, CSS ni JavaScript. Si cada botón, campo y menú debe ser el control propio de su sistema operativo, presupuestaría implementaciones específicas de plataforma. Para el [diseño actual](../design-system/README.md) elegiría la primera opción.

## Qué se puede conservar

| Área | Trabajo previsto |
| --- | --- |
| [Núcleo](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/mod.rs) | Reutilizar sesión, proveedores, búsqueda, adjuntos, comandos, skills y configuración. `Assistant::with_commands` acepta una función que recibe [estados completos y fragmentos de respuesta](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-core/src/session/types.rs). La ventana nueva puede consumirlos directamente. |
| [Escritorio](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/lib.rs) | Revisar los 84 comandos registrados. Algunos, como [`ask`](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/commands/chat.rs), solo delegan en el núcleo. Sustituir la integración de bandeja, instancia única, notificaciones, diálogos y portapapeles. Adaptar los [atajos de Wayland](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/desktop/portal.rs) y la [activación de la ventana](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/src/desktop/mod.rs). |
| [Voz](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/mod.rs) | Conservar la captura, la reproducción y el procesamiento de señal. Separar los eventos de voz y los [niveles de audio](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/crates/velt-desktop/src/audio/call/mod.rs) de `AppHandle` y los canales de Tauri. |
| [Interfaz](https://github.com/Andres77872/velt/tree/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/) | Rehacer las vistas e interacciones. El inventario de archivos versionados suma 11 042 líneas de TypeScript y 1 365 de CSS. Solo los ajustes ocupan 3 267 líneas de TypeScript. Se pueden conservar los catálogos de traducción y las especificaciones de diseño. |
| [Distribución](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/.github/workflows/release.yml) | Adaptar la compilación y los instaladores. Conservar el identificador de aplicación, las rutas de datos y credenciales, el modo portátil y el contrato del actualizador. |

## Opciones

| Opción | Encaje con Velt | Coste y principal incertidumbre |
| --- | --- | --- |
| Mantener Tauri | Ya cubre los flujos actuales. Sigue dependiendo del WebView del sistema. | Bajo. Es la referencia para comparar comportamiento y consumo. |
| [GPUI](https://gpui.rs/) y GPUI Kit | [TextView](https://gpui-kit.com/component/text-view/) admite Markdown seleccionable y actualizaciones progresivas. [MessageScroller](https://gpui-kit.com/component/message-scroller/) distingue cuándo el lector se aleja del final. [AccessKit](https://gpui.rs/docs/app/accessibility/) permite exponer controles a lectores de pantalla. | Alto. Validar foco, selección, accesibilidad y compatibilidad gráfica en los tres sistemas. |
| [Iced](https://github.com/iced-rs/iced) | Ofrece renderizado por GPU o software y [análisis incremental de Markdown](https://docs.rs/iced/latest/iced/widget/markdown/struct.Content.html#method.push_str). | Alto. Antes de elegirlo habría que demostrar la selección entre bloques y el uso con lectores de pantalla. El proyecto mantiene [abierto el seguimiento de accesibilidad](https://github.com/iced-rs/iced/issues/552). |

La [guía de instalación de GPUI Kit](https://gpui-kit.com/docs/installation/) indica Rust 1.100+, macOS 15+ y un controlador Vulkan en Linux. El entorno local usa Rust 1.95 y [Velt declara macOS 13](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/src-tauri/tauri.conf.json). Los requisitos de desarrollo dejan abierta la compatibilidad del binario con macOS 13 y 14. [GPUI tampoco deduce ese mínimo del compilador de sombreadores](https://gpui.rs/docs/platforms/macos/). Probaría los paquetes en Intel y Apple Silicon antes de decidir un cambio de soporte.

## Prueba que decidiría la migración

1. En Linux, activar la ventana oculta con el atajo global desde otra aplicación, escribir inmediatamente, pegar una captura y enviar. Repetir en Wayland y X11. Verificar que al crecer de barra a panel se conserva el foco.
2. Con un proveedor real, seleccionar y copiar texto mientras sigue llegando la respuesta. Comprobar tablas, código, citas, posición de lectura y cancelación contra el [comportamiento actual](https://github.com/Andres77872/velt/blob/30d5b6299f9138f99f81f24848cbe749ae6a5667/ui/lib/markdown.ts). Recorrer el flujo con teclado y lector de pantalla.
3. Comparar ambas compilaciones de producción en el mismo equipo. Medir arranque en frío, tiempo hasta poder escribir al reabrir, memoria de todos los procesos en reposo y CPU con el panel oculto. Como referencia histórica, [30 reaperturas en GNOME sin pantalla y XWayland](../fast_view/07-phase-0-results.md#82-measured) dieron 9,6 ms en el percentil 95 hasta enfocar el campo. Era una compilación de depuración y se midió desde la orden de mostrar la ventana.
4. Antes de sustituir Tauri, validar en los tres sistemas el paso de llamada compacta a transcripción sin reconectar, los atajos de voz, los datos existentes y la actualización desde una instalación anterior.

## Estimación y límites

Para una persona con experiencia en Rust de escritorio a tiempo completo y acceso a las tres plataformas, calcularía **3–5 meses en total**. Esta estimación inicial incluye 1–2 semanas para el prototipo en Linux, 5–8 para completar el chat, los ajustes y la accesibilidad, 3–5 para voz e integración con el escritorio y 3–5 para empaquetado y validación multiplataforma. La revisaría tras probar la edición de texto y el foco de la ventana.

Se verificó el árbol de dependencias normales de `velt-core` sin Tauri ni WebView y pasó `cargo check --locked --offline -p velt-core --lib`. La evaluación no incluyó un prototipo ni mediciones comparativas de rendimiento.
