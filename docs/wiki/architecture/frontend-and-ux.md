# Frontend & UX Architecture

Velt's frontend ([`ui/`](../../../ui/)) is a modular, zero-framework TypeScript SPA compiled by Vite 7 and hosted in the platform WebView (WebKitGTK on Linux, WKWebView on macOS, WebView2 on Windows).

> [!NOTE]
> Visual tokens, typography, and component aesthetics are specified separately in [Design System](../../design-system/README.md). This page documents the **shipped UI architecture, state patterns, security boundaries, keyboard contract, and accessibility invariants**.

---

## 1. Module Structure & State Flow

| Directory / File | Responsibility |
| --- | --- |
| `ui/main.ts` | Entrypoint: mounts shell, wires IPC events, bootstraps Rust state, coordinates feature modules. |
| `ui/state/store.ts` | Single mutable `appState` store (`session`, `settings`, `voice`, `skills`, `shortcut`, `updateSnapshot`, `bootstrapped`, `chosenSkill`, `referenceNames`, `launcher`, `clipboard`, dictation/call fields) + categorized error-key recovery sets (`CONNECTION_ERROR_KEYS`, `TOOLS_ERROR_KEYS`, `SKILL_ERROR_KEYS`, `ROUTE_ERROR_KEYS`, `VOICE_ERROR_KEYS`). |
| `ui/ipc/commands.ts`, `events.ts` | Centralized Tauri `invoke` wrappers and window/drag-drop/channel listeners. |
| `ui/shell/` | Static DOM shell (`template.ts`), theme & native window background sync (`theme.ts`), floating dock `ResizeObserver` (`dock.ts`), quick-entry launcher window sizing (`launcher.ts`, `window.ts`), hiding on focus loss (`blur_guard.ts`), transient status/alert banners (`status.ts`), update UI surfaces (`updates.ts`), reusable info/warning modal (`app_message.ts`). |
| `ui/features/` | Explicit `AppContext`-driven controllers: `feed.ts` (conversation list, auto-follow `#latest`, turn patching, citations, steps, follow-ups), `composer.ts` (drafts, attachments, profile/search controls), `popovers.ts` (Attach/Skills/Dictation popovers, `@`/`/` command listbox), `attachments.ts` (file/clipboard/drag-drop/lightbox), `shortcuts.ts` (panel & global chords, `Escape` chain), `voice/` (`chrome`, `dictation`, `call`, `read_aloud`). |
| `ui/settings/` | `SettingsPanel` (`panel.ts`, `context.ts`) orchestrating 5 tab controllers under `tabs/`: `connections.ts`, `skills.ts`, `tools.ts`, `voice.ts`, `general.ts`. |
| `ui/lib/` | `markdown.ts` (`Marked` + `DOMPurify` + block caching), `skill_frontmatter.ts` (lossless structured/raw YAML codec), `audio_viz.ts` (30 Hz `<canvas>` 2D meter), `i18n.ts` (`data-text`/`data-label`/`data-title`/`data-placeholder` localization), `dom.ts` (Lucide icons, platform shortcut formatting, `captureShortcut`). |
| `ui/styles/` | 10 modular stylesheets imported by `ui/style.css`: `tokens`, `base`, `shell`, `composer`, `voice`, `feed`, `dialogs`, `settings-tabs`, `responsive`, `accessibility`. Bundled Geist & Geist Mono fonts in `ui/assets/fonts/`. |

### Core State Patterns

- **Monotonic session sequence numbers:** Every `Event::Snapshot` carries a Rust `sequence`; `composer.ts` and `feed.ts` ignore out-of-order snapshots so late IPC arrivals cannot revert newer state.
- **No first-run flash:** `.panel.initializing > :not(.bar) { visibility: hidden }` holds content hidden until `bootstrap()` completes (`appState.bootstrapped = true`), then focuses `#setup button.primary` if unconfigured or `#question` if ready.
- **Hiding on focus loss:** Rust emits `panel-blur-hide` once focus has left the window (not while it is pinned, or during native dialogs, moves and file drops). The page then hides the panel only if `hide_on_blur` is on and `hasWorkInView()` finds nothing typed, attached, open or in progress. The global shortcut brings a panel that stayed visible back to the front.
- **Scoped async Settings (`runScoped` in `ui/settings/panel.ts`):** Replaces any global `busy` lock with per-task counters (`activeTasks: Map<string, number>`) and a `renderGeneration` guard (`isCurrent()`). Slow probes or model loads disable only their own trigger (`aria-busy`) and discard stale responses if the user switches tabs or closes Settings.
- **Dirty-check isolation (`hasEdits()` in `ui/settings/context.ts`):** Excludes `:disabled` controls and controls inside `[hidden]` ancestors; immediate-save toggles (like `#auto-update-check`) omit `name=` so they never trigger unsaved-changes prompts. Tools splits profile permissions from global search keys into separate sections; Skills compares canonical composed Markdown against `skillOriginalMarkdown` across Structured/Raw toggles.

---

## 2. Streaming Markdown & Sanitization Pipeline

Implemented in [`ui/lib/markdown.ts`](../../../ui/lib/markdown.ts) and [`ui/features/feed.ts`](../../../ui/features/feed.ts):

1. **Pre-sanitization rules (`Marked`):**
   - Down-levels Markdown headings by `+2` (clamped to `h6`) so answers never emit `<h1>` or `<h2>` and preserve document outline hierarchy.
   - Custom `link` renderer validates `/^https?:\/\//i` and renders safe non-citation links as readable plain text (`escaped` or `${label} (${escaped})`), dropping unsafe schemes (`javascript:`, `data:`, `file:`).
   - On the final (non-streaming) pass, `[S#]` citation markers are spliced by Unicode code-point offsets (`Array.from(turn.answer)`) prior to lexing.
2. **Strict `DOMPurify` boundary:**
   - Every HTML fragment runs through `DOMPurify.sanitize(html, { ALLOWED_TAGS: ALLOWED_MD_TAGS, ALLOWED_ATTR: [] })` — zero attributes and zero `<a>` tags survive sanitization.
   - Also exports `renderSanitizedNotes()` for GitHub release notes in the updater UI.
3. **Block-level incremental rendering (`syncAnswerBlocks`):**
   - Stream updates throttle at `60 ms` + `requestAnimationFrame`.
   - Top-level Markdown tokens are lexed via `markdownEngine.lexer` and cached in a `WeakMap` (`blockCache`). Completed turns take a fast-path in `patchTurn()` to preserve scroll position, open source panels, and DOM identity.
   - During streaming, if a user has an active text selection inside an existing block (`hasSelectionInside`), that block's DOM node is preserved rather than torn down; new prose words animate smoothly with `fadeNewWords()`.
4. **Post-sanitization DOM enrichment (pure DOM APIs / `.textContent`):**
   - Wraps `<pre><code>` in `.code-block` with a `.code-head` header bar (fence language label + Copy button) and `<pre tabindex="0" aria-label>` for keyboard scrolling.
   - Wraps `<table>` in `<div class="table-wrap" tabindex="0" role="region" aria-label>` for horizontal keyboard scrolling.
   - Sets the first number of each ordered list and an alignment class on table cells from the parsed Markdown, because the sanitizer drops every attribute. It leaves a block alone when raw HTML adds lists or tables of its own.
   - Rehydrates citation markers into interactive citation pills + hover card + expandable `<button.src-pill>` / `<ol.src-panel>` source drawer (clicking opens via Rust-validated `open_citation`).

---

## 3. Attachments, Clipboard Probing & Popovers

- **Non-intrusive clipboard probing (`clipboard_probe`):** On window reveal/focus, Rust inspects OS clipboard format metadata and change counters *without reading clipboard payloads* (`TARGETS` on Linux GTK, `NSPasteboard.types`/`changeCount` on macOS, `IsClipboardFormatAvailable` on Windows). When an image is detected, the composer shows a 1-click `"Paste image"` offer chip (and `@` menu option).
- **WebKitGTK paste fallback (`ui/features/shortcuts.ts`):** Because WebKitGTK often omits DOM `paste` events for image-only clipboards, pressing `Ctrl/Cmd+V` arms a `70 ms` fallback timer that falls back to `ipc.clipboardImage()` if no DOM `paste` event fired.
- **Long pasted text (`attach_text`):** A paste that doesn't fit in `#question` is stored whole in Rust as an attachment marked `pasted`, and the field is left as it was. The check counts each line break twice because WebKit did so until 2023, which reaches early macOS 13.
- **Transactional drag-and-drop (`attach_paths`):** Listens to Tauri's `onDragDropEvent` (ignored while any `dialog[open]` modal is active), displays a drop overlay, validates all dropped files in Rust before committing any of them, and enforces the 4-attachment / 6 MiB limit.
- **Full-resolution lightbox (`openAttachmentPreview`):** Fetches raw image bytes via `get_attachment_image`, mounts an `URL.createObjectURL(blob)` inside `<dialog>`, guarantees `URL.revokeObjectURL()` on `close`, and restores focus to the triggering chip.
- **Popovers & inline command menus (`ui/features/popovers.ts`):** `#attach-menu` (`role="menu"` / `role="menuitem"`) and `#skills-menu` (`role="dialog"`) support adaptive viewport flipping, `Home`/`End`/arrow key wrap, and focus restoration. Typing `@` or `/` in `#question` opens an inline `role="listbox"` (`#cmd-menu`) wired with `aria-activedescendant`.

---

## 4. Keyboard & `Escape` Precedence Contract

Defined in [`ui/features/shortcuts.ts`](../../../ui/features/shortcuts.ts) and [`ui/settings/panel.ts`](../../../ui/settings/panel.ts).

### Nested `Escape` Stack (Highest Priority First)

1. Dismiss open citation hover card (`feed.ts` capture listener).
2. Inside open `<dialog>` / Settings (`cancel` event):
   - Cancel active shortcut recording in General tab (stays in Settings).
   - Exit Skill Editor back to Skills library (prompting on unsaved edits).
   - Confirm discarding unsaved Settings edits, or close Settings / App Message / Lightbox modal (restoring focus to trigger, falling back to `#question` if trigger is detached/hidden).
3. Close `@` / `/` inline command listbox (`#cmd-menu`).
4. Close Attach / Skills / Dictation popovers (restoring focus to trigger button).
5. Cancel active dictation (recording or transcribing).
6. Stop active Read-Aloud playback.
7. Interrupt active Voice Call speech (if speaking) or end Voice Call.
8. Hide the Velt panel to the tray (`hide_panel`).

### Panel & Composer Shortcuts

| Action | Binding | Notes |
| --- | --- | --- |
| Open / focus Velt | `Ctrl+Shift+Space` *(default, configurable)* | Migrated from `Ctrl+Alt+Space` (`SHORTCUT_REVISION = 1`). |
| Send / Finish dictation / New line | `Enter` / `Shift+Enter` | Bare `Enter` while streaming is blocked with `error.turn_active` status. |
| New chat | `Ctrl/Cmd+N` | Prompts if draft/session has content (disabled when empty). |
| Attach file | `Ctrl/Cmd+O` | Opens native OS file dialog. |
| Open / close Settings | `Ctrl/Cmd+,` | Toggles Settings modal cleanly. |
| Stop stream / Stop speech / Interrupt call | `Ctrl/Cmd+.` | Universal stop/interrupt chord. |
| Start / finish dictation | Configurable (`Ctrl/Cmd+Shift+V` default; 6 presets) | Conflict-checked against global shortcut. |
| Start / end Voice Call | `Ctrl/Cmd+Shift+L` | Also accessible via `/voice` or the call button beside the microphone. |
| Mute / unmute mic (in call) | `Ctrl/Cmd+Shift+M` | — |
| Push-to-Talk (in call PTT mode) | Hold `Space` | Blocked when focus is in `input, textarea, select, [contenteditable]`; auto-released on `window.blur`. |
| Zoom in / out / reset | `Ctrl/Cmd` + `+` / `-` / `0` | Enabled via `zoomHotkeysEnabled: true` in `tauri.conf.json`. |

Browser defaults (`F5`, `Ctrl+R`, `Ctrl+P`, `F7`, `Alt+Left/Right`) are suppressed in `shortcuts.ts` so the panel behaves like a native desktop app.

---

## 5. Accessibility, CSP & Reflow Invariants

- **Strict CSP (`style-src 'self'`):** Zero inline `style="..."` HTML attributes are permitted in `ui/**/*.ts`, enforced automatically by `scripts/check.sh` and `scripts/check.ps1`. Dynamic layout measurements (such as `--dock-h` and popover coordinates) use CSSOM property writes (`element.style.setProperty(...)`) or `<canvas>` 2D rendering.
- **Live-region discipline:**
  - `#panel-status`: `role="status"` polite transient feedback (3.5 s auto-clear).
  - `#panel-alert`: `role="alert"` assertive errors with explicit dismiss button (`×`) and, for some, one button that fixes the cause (`alertActions` in `status.ts`).
  - `#answer-updates`: `sr-only` polite status diffed on full announcement string (`lastAnnouncement`) to avoid repeated announcements.
  - `#settings-status`: dynamically switches between `role="status"` and `role="alert"`.
  - Rolling captions and timers **never** use `aria-live`.
- **Focus Not Obscured (WCAG 2.4.11):** `ui/shell/dock.ts` runs a `ResizeObserver` on the floating composer/voice dock and updates `--dock-h`, which sets `.feed` `padding-bottom` and `scroll-padding-block` so focused elements in the conversation never hide behind the dock. Overlay `#latest` sits at `bottom: calc(var(--dock-h) + 8px)` with hysteresis (`>64 px` show / `<32 px` hide) to avoid layout shift.
- **Responsive & 200% zoom reflow (`ui/styles/responsive.css`):**
  - Container queries at `@container panel (max-width: 540px)` and `(max-width: 440px)` keep narrow `420 px` English and Spanish layouts overflow-free (`.composer .chip-button > span` is `sr-only` with `aria-label` + `title`).
  - `@media (max-width: 360px)` stacks `.model-field`, `.shortcut-field`, and `.field-pair`.
  - `@media (max-height: 320px)` (200% zoom on `704×520` → `352×260` CSS px) shrinks `.bar` to `36 px`, switches `.composer-wrap` back to normal flow, hides `.foot` during active chat, and compacts controls.
- **Media-feature parity (`ui/styles/accessibility.css`, `tokens.css`):** Explicit support for `prefers-reduced-motion`, `prefers-reduced-transparency`, `prefers-contrast: more`, and `forced-colors: active` across Light, Dark, and System themes.
- **EN/ES localization parity:** Both `locales/en.json` and `locales/es.json` maintain 774 identical keys and `{placeholder}` sets, verified by `catalogs_have_exact_key_and_placeholder_parity` (`crates/velt-core/src/locale.rs`).

> For the few tracked minor UI/UX follow-ups (`flashCopied` rapid re-click bug, `.cite-card` WCAG 1.4.13 hover fix, border contrast polish on 6 controls, `Shortcut::from_str` test coverage, and manual screen-reader QA), see [Open Backlog & Deferred Blueprints](../roadmap/backlog-and-deferred.md#5-minor-open-uiux-design-system-and-accessibility-items).
