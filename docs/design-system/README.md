# Velt design system

Velt opens as a compact keyboard launcher and expands into a floating conversation. The same GPUI and GPUI Kit interface runs on Linux, Windows and macOS.

## Native implementation

| Area | Source |
| --- | --- |
| Colors, font sizes, zoom, button states and focus outlines | [style.rs](../../native/src/style.rs) |
| Bundled Geist and Geist Mono fonts | [Fonts](../../native/fonts/) and [OFL license](../../native/fonts/OFL.txt) |
| Window layout, visibility, keyboard events and system appearance | [panel.rs](../../native/src/panel.rs) |
| Composer, menus, commands, file handling, voice and reading | [Panel components](../../native/src/panel/) |
| English and Spanish text, help and shortcut labels | [Catalogs](../../locales/) and [native guide](../../native/src/panel/keys.rs) |
| User flows and verification | [Interface architecture](../wiki/architecture/frontend-and-ux.md) and [migration record](../281226_interfaz_nativa_velt/MIGRACION_GPUI.md) |

## Interaction principles

1. The global shortcut focuses the draft. Expand in place when the question needs more space.
2. Let the user choose attachments, skills, clipboard contents and web search. Explain command overrides before sending.
3. Show the current operation during a request. Keep timing and source information available after it completes.
4. Let readers pause following a stream and return to the latest text. Preserve the draft when the panel is hidden.
5. Keep neutral surfaces opaque and group with ground and space before adding an outline. Reserve blue for the primary action, links, switches that are on and keyboard focus. Mark a selected row with a neutral ground. Pair status color with a label or icon.
6. Keep connection keys out of saved drafts and visible feedback. Show the destination before a resend or a change of connection.
7. Show one recommended action per view. Move secondary actions to an icon with a tooltip or to a disclosure.
8. Test the quick launcher, long answers, dialogs, settings, dictation and calls in both languages and at each text size.

## Design references

The [visual audit of 29 December 2026](../211226_auditoria_ux_velt/AUDITORIA_VISUAL.md) records the problems, references and decisions behind the current look.

[Foundations](foundations.md), [components](components.md), [content](content.md) and [accessibility](accessibility.md) retain the design goals and the original web examples. Use the Rust code above as the source for current behavior. Verify platform-specific accessibility and visual behavior on each operating system.
