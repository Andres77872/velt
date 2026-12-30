# Components & Interaction Patterns

The [native component map](../wiki/architecture/frontend-and-ux.md#component-map) links to GPUI implementations.

## Current native components

| Component | Pattern |
| --- | --- |
| **Quick entry** | One editor row with its controls below. No title bar or footer. |
| **Editor** | **+** and search on the left. Model, microphone, call and send on the right. The focused editor uses a `control` boundary without a halo. |
| **Ready screen** | One question, the editor and up to four suggested actions as rows with an icon and their `#` command. |
| **Menus** | Open next to the editor and size to their content. The highlighted row uses `raised`. A count or hint appears only when it helps. |
| **Conversation** | The question sits in a neutral bubble. The answer has no container. One line reports progress and then the elapsed time. |
| **Answer actions** | Icons with a tooltip and an accessible name. Copy turns into a check mark. |
| **Failure** | A `well` card that names the problem and offers the recovery as a button. |
| **Dialog** | A compact card over a `scrim`, with the recommended action on the right. A permanent action uses `bad`. The export preview uses the wide variant. |
| **Notice** | One line above the editor with an optional action, such as **Previous chat** after starting a new one. |
| **Settings** | A sidebar with seven sections that becomes an icon rail in a narrow window. The header holds the title, back and close. |
| **Settings rows** | Boxed groups with a label, an optional explanation and one control at the right. Libraries show a switch and put the remaining actions behind “…”. |
| **Save bar** | Appears after a change with “Unsaved changes” and **Save**. Editors always show it. Language, appearance and switches apply at once. |
| **Call** | Phase, model and caption beside round icon buttons. Hang up is the only red one. |

Build a button from the helpers in [style.rs](../../native/src/style.rs): `button` for icons, `labelled` when the text is visible, `primary` for the recommended action and `filled` for another ground. Settings add `secondary`, `danger`, `toggle`, `option` and `segments` in [settings.rs](../../native/src/panel/settings.rs).

## Original design targets

The sections below keep the targets and the CSS and DOM examples of the earlier web interface for comparison.

---

## 1. Window Shell, Title Bar & Launcher

- **Files:** `ui/shell/{template,launcher,window,updates}.ts`, `ui/styles/shell.css`.
- **Title bar (`.bar`, `48 px`, `data-tauri-drag-region`):** `--surface` ground with no bottom border; `24 px` `--primary` `.brand` tile + `"Velt"` `.wordmark`; `#voice-pill` (visible only during calls); icon buttons (`34 px`) for New chat (disabled when empty), Settings (`.has-update` `--accent` dot, or `.has-update-warn` `--warn` dot for unsigned macOS/Windows manual updates), and Hide.
- **Launcher mode (`.panel[data-state="launcher"]`):** Triggered on empty reveal; hides `.bar` and shrinks the window dynamically via `ui/shell/window.ts` to fit the compact composer + `.launcher-keys` footer hints (`↵ ask`, `@ context`, `/ skills`, `Esc hide`). Sending grows the same window to panel size in one native resize while the feed fades in — never handing off to a second window.
- **Losing focus:** The window hides only when nothing is typed, attached, open or in progress (`hasWorkInView()` in `ui/shell/blur_guard.ts`), and never when it is pinned or *Hide when you switch to another app* is off. Hiding on purpose (`Esc`, Hide, the global shortcut) doesn't ask.
- **Empty & first-run screens (`template.ts`):**
  - **Ready** shows the question field, up to two task suggestions and a searchable More actions dialog. Command shortcuts replace recognized prefixes only, keeping literal tags and spacing in the draft.
  - *First run (`#setup`):* `--selected` tile + `"Connect a model"` + primary `New connection` button + keychain/provider notes. The composer remains usable so drafts typed before connecting are preserved.

**Do** keep drafts when hiding the launcher. **Don't** block typing behind first-run setup or hide work in progress.

---

## 2. Composer & Context Menus (`@`, `/`, Attach, Skills)

- **Files:** `ui/features/{composer,attachments,popovers,shortcuts}.ts`, `ui/styles/composer.css`.
- **Composer (`#composer`):** `--glass` card (`radius 20`, `--control-subtle` edge; `--primary` edge + `--shadow-focus` + transparent `2 px` forced-colors outline when focused; `--bad` edge while dictating).
  - **Chips row:** Attachments (sibling preview + remove buttons), active Skill chip, and dashed `--control-subtle` **clipboard offer chip** (`button.clipboard-offer`) shown only when non-intrusive metadata probing (`clipboard_probe`) detects an image and hidden after attach until clipboard change count advances.
  - **Toolbar** groups Attach, Skills and web search on the left. A ready search provider uses a pressed toggle. When setup is needed, the search button opens the relevant field. The right side holds the model and key status, microphone, call control when available, and Send or Stop. A late Stop click cannot send a draft during the first 800 ms after generation.
  - **Connection status** — Profiles that need a key include “No key” in the native select and show a warning symbol. The presence of a credential does not establish that a request succeeded.
  - **Question limit:** 16,000 characters. `#question-room` counts down the last 1,000. Pasted text that doesn't fit becomes a chip, `#panel-status` says so, and the field is left as it was.
- **Menus** are siblings of `#composer` inside `.composer-slot`. Their labels follow the text size setting.
  - `#attach-menu` (`role="menu"`): Choose a file (`Ctrl+O`), Paste image (`Ctrl+V`), Attach clipboard text.
  - `#skills-menu` (`role="dialog"`): Filter field + enabled skills with description & reference checkboxes.
  - `#cmd-menu` groups `#cmd-list` and pinned help. The listbox mounts while open. `#` offers commands, `@` offers context and `/` offers skills and actions. Alt+Down enters the list. Alt+Up or Shift+Tab returns to the field. A query without matches leaves Enter available to send literal text.

**Do** show all attached context visibly before send and never read clipboard contents until the user acts. **Don't** steal `Enter` when `/` filtering has zero matches, change what a button does under the pointer, or cut pasted text.

---

## 3. Turn, Steps, Streaming, Evidence & Recovery

- **Files:** `ui/features/feed.ts`, `ui/lib/markdown.ts`, `ui/styles/feed.css`.
- **Turn anatomy (`.turn`):**
  1. **Question** uses a right-aligned heading with context metadata. After six rendered lines it folds to three lines, or one in a short window. Recheck on resize. The disclosure control keeps its expanded state.
  2. **Steps** open during generation by default. When the user opts to keep the beginning visible they start closed to avoid shifting the text on completion. A manual toggle takes precedence. A wait of ten seconds updates the summary.
  3. **Answer:** Block-cached Markdown prose (`72ch` max), inline code on `--raised`, `.code-block` (`--bar`, `radius 12`, header with mono lang + Copy button flashing `"Copied"` in `--accent`, focusable `<pre tabindex="0">`), and scrollable `.table-wrap[tabindex="0"][role="region"]`. Numbered lists keep their first number when a code block splits them, table columns keep their alignment, and task items show `☑`/`☐`.
  4. **Answer bar (completed turns):** `.src-pill` (overlapping `20 px` favicon stack + `"N sources"` + caret, `aria-expanded`) beside Copy and Listen icon buttons (`30 px`). Expanding opens `.src-panel` in place with numbered sources, mono host/path, and excerpts.
  5. **Citations** use numbered controls and a shared text preview. Enter opens the selected source through Rust. The hover behavior and native reader experience with live sources still need verification.
  6. **Follow-ups** are optional. Selecting one adds it to the draft without sending. Edit copies the visible question, asking before appending. Regenerate requires confirmation and only applies to the latest completed text turn. Export previews one question and its Markdown answer before opening the system save dialog.
  7. **Failure card (`.turn-feedback.failure`):** `--error-surface` + `--bad` title naming what failed and what was kept, plus contextual recovery actions. When the model requires a missing key, Add API key opens that turn’s connection at its password field. Save and return restores focus to Retry without sending. A stopped answer still offers Retry.
- **Scrolling and reading** use the header. During generation `#latest` can pause or resume following. Scrolling up pauses. After completion the jump appears beyond 64 px and hides within 32 px. F6 opens the latest answer. F6 or Escape returns to the draft with its selection.
- **Previous chat** offers one return path in memory. A connection change with work present shows the destination, pending context and relevant limitations. Review and sending are separate actions. New chat offers a reversible start and a separate permanent removal option.

**Do** keep completed-turn DOM nodes stable during streaming and preserve drafts on failure. **Don't** auto-scroll a reader who scrolled up or auto-send clicked follow-ups.

---

## 4. Voice Dock, Dictation & Banners

- **Voice Call** uses the same `#voice-dock` in the compact window and under the transcript. The title bar contains the timer, transcript toggle and window controls. The dock shows the current phase and live caption beside an audio meter. Mute, Interrupt and Hang up stay in place during state changes. Interrupt stays disabled until there is work to interrupt. Hang up uses `--bad` and a phone icon. Hands-free, push-to-talk, its hold button and Attach sit below the controls. At widths up to 530 CSS px the compact view stacks the rows. In a short expanded view the icon buttons keep their accessible names. See [call behavior](../fast_view/08-voice-calls.md).
- **Dictation (`ui/features/voice/dictation.ts`):** Supports 4 modes (`toggle`, `push_to_talk`, `hybrid`, `auto_stop`) with `#ptt-inline` (zero layout jump + `72 px` drag-to-cancel hysteresis) and `#dictation-bar` transcribing spinner.
- **Banners (`ui/shell/{updates,status}.ts`):** One-line notices above the dock (`radius 12`): `#update-banner` (`--bar` + `--accent`, or `data-tone="warning"` `--warn` for unsigned macOS/Windows), `#panel-alert` (`--error-surface` + `--bad`, dismissible, with one action when the fix takes one click, such as `Turn on images and send`), `#panel-status` (auto-clears after 3.5 s), and `#context-notice` (dashed `--control-subtle`).

---

## 5. Dialogs, Settings & Controls

- **Settings** uses a 660 × 474 dialog with six tabs. A native section selector takes over at 680 CSS px or below and when text size is enlarged.
  - *Connections:* Profile list (`Active` pill, `No key` / `Session key` subline) beside connection form (provider, base URL, API key + session toggle, model ID + 50-item paginated `Load models`, capability checkboxes that picking a model fills in, `Test connection` / `Save` / `Remove`). A problem with the key shows next to its field (`#key-error`, `aria-invalid`); typing the ID is suggested only when the server has no model list.
  - **Commands** provides direct access to Use and Edit. Secondary actions are in a disclosure. A field error keeps the form intact and receives focus.
  - **Skills** includes filtering, import, export, library actions and structured or Markdown editing.
  - *Tools:* Per-connection `role="switch"` toggle (`Web search`) and search provider, decoupled from global search-provider key management.
  - **Voice** separates the credential form from the task groups for dictation, calls, synthesis and devices. The shortcut tester leaves the microphone off.
  - **General** applies language, text size, appearance and local switches immediately. Keeping the first line in view and desktop notices for hidden answers are both opt-in. The global message and call shortcuts share a save action.
- **Switches & mode cards:** `input[type="checkbox"][role="switch"]` (`30 × 18` track, `12 px` thumb) with visible state label; radio `.mode-card`s use `--selected` fill + `--focus` inset ring.
- **Confirmations** — Native dialogs in `ui/lib/dom.ts` identify the decision and explain its consequences. Standard confirmations open on Cancel. The unsaved changes dialog opens on Keep editing, followed by Save and the separate Discard action. Escape keeps the draft. When both forms in Voice or Tools have changed, Save all checks both before the first write.
- **App Message modal (`showAppMessage`, `ui/shell/app_message.ts`, `dialogs.css`):** Reusable info/warning modal used for macOS and Windows manual upgrade guides (copyable Terminal/PowerShell command block, numbered steps, sanitized expandable release notes).
- **Image lightbox** previews the prepared copy. A reduced image shows its final dimensions and size. Actual size opens a scrollable, keyboard-accessible view. Closing revokes the blob URL and restores chip focus.
- **Drop overlay (`.drop-overlay`, `feed.css`):** `8 px` inset, `2 px` dashed `--accent`, `pointer-events: none`, ignored while any `dialog[open]` is active.
- **Button hierarchy:** `primary` (one per view, `--primary`/`--on-primary`), `secondary` (`--control` edge), `quiet` (`--muted` → `--text`), `icon` (`34 px` title/toolbar, `30 px` answer bar), `mini` (`24 px`), `danger` (`--bad`). Hover `--raised-hover`; disabled `50%` opacity.
