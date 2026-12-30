# GPUI interface and interactions

The [panel](../../../native/src/panel.rs) is a GPUI entity. [GPUI Kit](https://gpui-kit.com/docs/installation/) supplies inputs, textareas, Markdown rendering, structured controls, icons and themes. [Velt's palette](../../../native/src/style.rs) controls the application surfaces, typography, focus and spacing.

## Component map

| File under [native/src/panel](../../../native/src/panel/) | Responsibilities |
| --- | --- |
| `composer.rs` | Window controls, compact layout, editor, attachments, search, model picker, send, footer, notices and the dialog frame. |
| `menus.rs` and `ranking.rs` | Profile chooser, context menu, skills, slash actions and ranked command completion. |
| `feed.rs` | Conversation, source buttons, question folding, provider progress, code blocks, reading and recovery actions. |
| `review.rs` | Compact dialogs. Review before changing conversations or resending a request. Save and restore the draft selection, scroll position, selected skill and references. Preview a Markdown export. |
| `attachments.rs` | Native chooser, drops and explicit clipboard actions. The [type probe](../../../native/src/clipboard.rs) only requests format names. |
| `voice.rs` | Dictation, read-aloud, voice shortcuts, call transcript, meters and call controls. |
| `keys.rs` | Searchable F1 and More actions guides, shortcut recorder and microphone-free shortcut test. |
| `notice.rs` | Routes audio problems to voice settings and lets the user explicitly enable image input and resend. |
| `settings.rs` and `settings/` | Sidebar, header, save bar and shared rows. Connections, commands, skills, search tools, audio, general preferences and updates. |

## Session and rendering

The main window starts at 704 × 520 logical pixels. Quick entry is 104 pixels high and holds the editor on one row and its controls below. It stays compact while the draft fits on one measured line. The window expands for longer text, menus, a question or a call. The compact call view is 188 pixels high. Call controls can switch between a compact view and the transcript. The engine survives window recreation.

The composer saves edits in the in-memory assistant. When a request finishes preparing, it clears the question only if the user has not edited it in the meantime. A completed request can be copied, spoken, edited into a draft or exported. Regeneration is offered for the last completed regular reply and requires confirmation. The existing answer stays in the transcript.

A new chat keeps the previous conversation and shows a notice with **Previous chat** to undo it. A dialog asks first only when an earlier chat in memory would be replaced. Switching profiles reviews the destination before sending any new text. Restoring checks whether the original provider and model are still available. Missing skills and references are removed from the restored selection with a notice.

The response view uses GPUI Kit Markdown with raw HTML disabled and no model-directed image loads. A source button resolves its URL through the assistant using the turn and citation IDs. The displayed citation markers use character offsets. Copy and Markdown export use the original response. A paused reader can follow new text again or jump to the latest answer.

## Context and settings

- Paste an image or drop files. The **+** button also opens explicit file, clipboard and skill choices. Text that would exceed the 16,000-character question limit goes through the attachment validator.
- With System appearance selected, the window updates when GPUI reports a theme change. On X11 and XWayland, the panel requests the clipboard TARGETS list on focus. On pure Wayland the panel keeps a manual paste action to avoid taking the selection from GPUI. Windows and macOS use the format list and pasteboard types.
- Type `#` to search enabled commands by name, alias, subsequence or description. Usage boosts close results. An empty query puts the three highest-scoring recent commands first. The core resolves the actual invocation and validates command permissions.
- Type `/` for skills and the `/new` and `/voice` actions. The latter requires a configured route and voice key. Use `@` to search context choices. Tab completes and Enter selects.
- Settings can reuse a compatible connection's key in memory. The core checks the route. The UI tracks the source ID and displays the key state. It never fills an input with a saved key.
- Use Alt+Down to focus suggestions. Alt+Up or Shift+Tab returns to editing. More actions filters commands, the most recent enabled skill, file selection and clipboard suggestions. Selecting a clipboard suggestion fills a blank draft and leaves the send decision to the user.
- The structured skill editor supports simple name and description fields, preserves additional header lines and retains raw editing for complex YAML. The core checks the file revision when saving.
- A form checkpoint excludes credentials. A bar with **Save** appears once something has changed and stays visible in editors. Leaving a changed form offers save, discard and continued editing. Query filters do not count as changes.

## Keyboard and accessibility checks

Every control built by [style.rs](../../../native/src/style.rs) sets a role, an accessible name and `tab_index(0)`. In GPUI, `tab_stop(true)` alone does not make an element focusable. Keep these rules when adding a control.

- Tab and Shift+Tab reach every control, and Enter or Space activates it. A mouse click leaves the text cursor in the draft.
- The focus ring only appears with keyboard use. `reveal_focus` scrolls the focused control into view once and then leaves the wheel to the user.
- Dialogs keep Tab inside and return the focus on close. Enter accepts the recommended action, except when that action permanently removes a chat.
- Switches expose `Role::Switch`, single choices expose `Role::RadioButton`, and toolbar toggles expose their pressed state.

Use F1 and the [shortcut table](../../../README.md#2-everyday-shortcuts--controls) as the starting point. Check keyboard focus after closing the guide, a settings form, file dialog, image preview and confirmation. Esc first dismisses the active overlay. During voice interaction it stops dictation, playback or the call. The interruption shortcut stops speech while keeping the call connected.

Check both languages, light and dark themes, the three text sizes, zoom and a narrow window. Tab through actionable controls and verify labels with the native accessibility tools on each OS. The [design system](../../design-system/README.md) specifies visual and keyboard expectations. A successful build alone does not establish screen reader support.
