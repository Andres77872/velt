# Components & Interaction Patterns

Component specifications and interaction Do/Don't rules synced to the shipped `ui/` implementation.

---

## 1. Window Shell, Title Bar & Launcher

- **Files:** `ui/shell/{template,launcher,window,updates}.ts`, `ui/styles/shell.css`.
- **Title bar (`.bar`, `48 px`, `data-tauri-drag-region`):** `--surface` ground with no bottom border; `24 px` `--primary` `.brand` tile + `"Velt"` `.wordmark`; `#voice-pill` (visible only during calls); icon buttons (`34 px`) for New chat (disabled when empty), Settings (`.has-update` `--accent` dot, or `.has-update-warn` `--warn` dot for unsigned macOS/Windows manual updates), and Hide.
- **Launcher mode (`.panel[data-state="launcher"]`):** Triggered on empty reveal; hides `.bar` and shrinks the window dynamically via `ui/shell/window.ts` to fit the compact composer + `.launcher-keys` footer hints (`↵ ask`, `@ context`, `/ skills`, `Esc hide`). Sending grows the same window to panel size in one native resize while the feed fades in — never handing off to a second window.
- **Losing focus:** The window hides only when nothing is typed, attached, open or in progress (`hasWorkInView()` in `ui/shell/blur_guard.ts`), and never when it is pinned or *Hide when you switch to another app* is off. Hiding on purpose (`Esc`, Hide, the global shortcut) doesn't ask.
- **Empty & first-run screens (`template.ts`):**
  - *Ready:* `"What can I help with?"` (`display`), centered composer, and suggestion chips.
  - *First run (`#setup`):* `--selected` tile + `"Connect a model"` + primary `New connection` button + keychain/provider notes. The composer remains usable so drafts typed before connecting are preserved.

**Do** keep drafts when hiding the launcher. **Don't** block typing behind first-run setup or hide work in progress.

---

## 2. Composer & Context Menus (`@`, `/`, Attach, Skills)

- **Files:** `ui/features/{composer,attachments,popovers,shortcuts}.ts`, `ui/styles/composer.css`.
- **Composer (`#composer`):** `--glass` card (`radius 20`, `--control-subtle` edge; `--primary` edge + `--shadow-focus` + transparent `2 px` forced-colors outline when focused; `--bad` edge while dictating).
  - **Chips row:** Attachments (sibling preview + remove buttons), active Skill chip, and dashed `--control-subtle` **clipboard offer chip** (`button.clipboard-offer`) shown only when non-intrusive metadata probing (`clipboard_probe`) detects an image and hidden after attach until clipboard change count advances.
  - **Toolbar:** Left: Attach, Skills (`.chip-button > span` is `sr-only` with `aria-label` + `title`), and `#search-toggle` (`aria-pressed`, `--selected` + `--accent` when active; dashed `--warn` `.unavailable` state when enabled without a working route; pressing it then opens the settings it needs). Right: `.profile-picker` capsule (the only item that shrinks in a narrow row), mic button, `#voice-call-button` (with a Fish key, while no answer is running), and the main action: Send (`--primary` capsule), or Stop (`--raised`+`--control`) while an answer is running. No other action uses that slot, and Send stays off for 800 ms after an answer ends, so a late click meant for Stop does nothing.
  - **Question limit:** 16,000 characters. `#question-room` counts down the last 1,000. Pasted text that doesn't fit becomes a chip, `#panel-status` says so, and the field is left as it was.
- **Menus (`.popover`, `#attach-menu`, `#skills-menu`, `#cmd-menu`):** Siblings of `#composer` inside `.composer-slot` (`--glass`, `radius 16`, `padding 5`, `--shadow`, `11 px` rows).
  - `#attach-menu` (`role="menu"`): Choose a file (`Ctrl+O`), Paste image (`Ctrl+V`), Attach clipboard text.
  - `#skills-menu` (`role="dialog"`): Filter field + enabled skills with description & reference checkboxes.
  - `#cmd-menu` (`role="listbox"`, `aria-activedescendant`): `@` opens clipboard image/text, file picker, and skills; `/` opens enabled skills (`/slug`) plus `/new` and `/voice`. Keys route to `#cmd-menu` ahead of Enter-to-send; when filtering leaves zero matches, the menu closes so paths like `/etc/hosts` send normally.

**Do** show all attached context visibly before send and never read clipboard contents until the user acts. **Don't** steal `Enter` when `/` filtering has zero matches, change what a button does under the pointer, or cut pasted text.

---

## 3. Turn, Steps, Streaming, Evidence & Recovery

- **Files:** `ui/features/feed.ts`, `ui/lib/markdown.ts`, `ui/styles/feed.css`.
- **Turn anatomy (`.turn`):**
  1. **Question bubble:** Right-aligned `--raised` bubble (no border, `radius 16 16 6 16`, max `60ch`) + muted sent-context metadata (attachments, skill, or `"Spoken · m:ss"`).
  2. **Steps (`<details>`):** Open while running with active-step shimmer and `"N steps · T s"`. The active step says what is happening (`Waiting for the model…`) and turns into its past-tense receipt when it ends; after 10 s without a reply the summary reads `The model is taking a while…`. Collapses on completion into `"Worked for T s · …"` while preserving `<details>` DOM node and user toggle (`dataset.touched`). Omitted on failed/stopped turns.
  3. **Answer:** Block-cached Markdown prose (`72ch` max), inline code on `--raised`, `.code-block` (`--bar`, `radius 12`, header with mono lang + Copy button flashing `"Copied"` in `--accent`, focusable `<pre tabindex="0">`), and scrollable `.table-wrap[tabindex="0"][role="region"]`. Numbered lists keep their first number when a code block splits them, table columns keep their alignment, and task items show `☑`/`☐`.
  4. **Answer bar (completed turns):** `.src-pill` (overlapping `20 px` favicon stack + `"N sources"` + caret, `aria-expanded`) beside Copy and Listen icon buttons (`30 px`). Expanding opens `.src-panel` in place with numbered sources, mono host/path, and excerpts.
  5. **Citations & `#cite-card`:** Numbered `--selected`/`--accent` capsules added at completion; hover or keyboard focus opens one shared `#cite-card` (`role="tooltip"`, outside links in DOM, plain text only, zero controls inside); `Enter` opens via Rust-validated `open_citation`.
  6. **Follow-ups (`.followups`):** Opt-in (Settings → General, off by default), latest completed turn only; activating inserts text into `#question` and focuses it without auto-sending.
  7. **Failure card (`.turn-feedback.failure`):** `--error-surface` + `--bad` title naming what failed and what was kept, plus contextual recovery actions (`Retry`, `Answer without search`, `Edit connection`, etc.).
- **Scrolling & `#latest`:** On send, the new turn pins `12 px` below the top of `#feed` with reserved `min-height`; auto-follow runs only within `64 px` of the live edge. Scrolling up reveals the floating `#latest` capsule (`> 64 px` show / `< 32 px` hide) with a pulsing `--accent` dot while streaming.

**Do** keep completed-turn DOM nodes stable during streaming and preserve drafts on failure. **Don't** auto-scroll a reader who scrolled up or auto-send clicked follow-ups.

---

## 4. Voice Dock, Dictation & Banners

- **Voice Call dock (`#voice-dock`, `ui/features/voice/{chrome,call}.ts`, `ui/styles/voice.css`):** Replaces `#composer` (`--glass`, `radius 20`, border tracks `data-phase`: `--accent` speaking, `--warn` muted) with `<canvas>` visualizer, phase label, live hint/interim transcript, `#voice-dock-attachments`, Attach, Mute, Auto/PTT toggle, Hold-to-talk (PTT), Interrupt, and End (`--bad`). At `≤ 540 px` Mute, Hold-to-talk, Interrupt and End show only their icon, with the text hidden visually and repeated in `title`. Spoken turns render as normal `#feed` turns so replies can be copied and cited.
- **Dictation (`ui/features/voice/dictation.ts`):** Supports 4 modes (`toggle`, `push_to_talk`, `hybrid`, `auto_stop`) with `#ptt-inline` (zero layout jump + `72 px` drag-to-cancel hysteresis) and `#dictation-bar` transcribing spinner.
- **Banners (`ui/shell/{updates,status}.ts`):** One-line notices above the dock (`radius 12`): `#update-banner` (`--bar` + `--accent`, or `data-tone="warning"` `--warn` for unsigned macOS/Windows), `#panel-alert` (`--error-surface` + `--bad`, dismissible, with one action when the fix takes one click, such as `Turn on images and send`), `#panel-status` (auto-clears after 3.5 s), and `#context-notice` (dashed `--control-subtle`).

---

## 5. Dialogs, Settings & Controls

- **Settings (`ui/settings/panel.ts`, `tabs/*.ts`, `ui/styles/{dialogs,settings-tabs}.css`):** `660 × 474`, `radius 20`, `--layer` over `--scrim`, segmented tabs (`--raised` track, `--layer` + `--shadow-raised` active tab) across 5 tabs:
  - *Connections:* Profile list (`Active` pill, `No key` / `Session key` subline) beside connection form (provider, base URL, API key + session toggle, model ID + 50-item paginated `Load models`, capability checkboxes that picking a model fills in, `Test connection` / `Save` / `Remove`). A problem with the key shows next to its field (`#key-error`, `aria-invalid`); typing the ID is suggested only when the server has no model list.
  - *Skills:* Filter, Import, New skill, skill list (Enable/Disable, Edit, Duplicate, Export, Use in draft, Delete), and Structured/Raw YAML editor with reference chips.
  - *Tools:* Per-connection `role="switch"` toggle (`Web search`) and search provider, decoupled from global search-provider key management.
  - *Voice:* Fish Audio key, 2×2 dictation `.mode-card` radios, shortcut selector + conflict warning, call input mode cards, TTS model/voice catalog/preview/speed, and device pickers + live mic test.
  - *General:* Language, Appearance (`System`/`Light`/`Dark`), `Suggest follow-up questions`, `Keep always in front` and `Hide when you switch to another app` switches, press-to-record Global shortcut, Updates section (auto-check switch, `<progress>`, sanitized release notes), and Quit Velt.
- **Switches & mode cards:** `input[type="checkbox"][role="switch"]` (`30 × 18` track, `12 px` thumb) with visible state label; radio `.mode-card`s use `--selected` fill + `--focus` inset ring.
- **Confirmation (`confirmAction`, `ui/lib/dom.ts`):** `380 px`, `radius 20`, `--layer`, question title, what will be lost, Cancel focused first, verb-named confirm action.
- **App Message modal (`showAppMessage`, `ui/shell/app_message.ts`, `dialogs.css`):** Reusable info/warning modal used for macOS and Windows manual upgrade guides (copyable Terminal/PowerShell command block, numbered steps, sanitized expandable release notes).
- **Image lightbox (`ui/features/attachments.ts`, `dialogs.css`):** Up to `960 px` wide, `radius 20`, filename + byte size + close header over `--surface`, revoking `blob:` URL and restoring chip focus on `close`.
- **Drop overlay (`.drop-overlay`, `feed.css`):** `8 px` inset, `2 px` dashed `--accent`, `pointer-events: none`, ignored while any `dialog[open]` is active.
- **Button hierarchy:** `primary` (one per view, `--primary`/`--on-primary`), `secondary` (`--control` edge), `quiet` (`--muted` → `--text`), `icon` (`34 px` title/toolbar, `30 px` answer bar), `mini` (`24 px`), `danger` (`--bad`). Hover `--raised-hover`; disabled `50%` opacity.
