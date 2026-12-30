# Accessibility Contract

Velt targets WCAG 2.2 AA in both themes. Check the [current keyboard contract](../wiki/architecture/frontend-and-ux.md#keyboard-and-accessibility-checks), [shortcuts](../../README.md#2-everyday-shortcuts--controls) and [native controls](../../native/src/style.rs) with the platform accessibility inspector and screen reader. Include keyboard-only navigation, increased text size and system appearance changes.

> The HTML, ARIA and axe examples below document the earlier interface. Check the equivalent native roles, labels and focus order on each desktop. The prior browser audit cannot establish accessibility of the GPUI controls.

---

## 1. Contrast & Non-Text Rules

- Body and secondary text ≥ **4.5:1** on every surface, including composited `--glass` over `--surface` (≥ 15:1).
- Interactive control boundaries (`--control-subtle`, `--control`), focus rings (`--focus`), and primary fills (`--primary`) ≥ **3.0:1** against every adjacent ground.
- `--border` is strictly decorative (< 3:1) and must **never** be the sole boundary identifying an interactive control.
- Status (`--ok`, `--warn`, `--bad`) always pairs color with text and/or an icon — never hue alone.

---

## 2. ARIA & Semantics Contract

| Component / Pattern | Required Semantics |
| --- | --- |
| **Composer / launcher field** | `<textarea>` with localized `aria-label` and `aria-describedby` pointing to the send hint and to the characters left (`#question-room`). |
| **Search** | A setup button when a key or capability is missing. Otherwise show the state in text and expose `aria-pressed`. The description identifies the route or explains why a command disables search. |
| **`#`, `@`, `/` menus** | The multiline field controls a listbox through `aria-controls` and `aria-activedescendant`. Mount the selected option before referencing it. Keep keyboard help outside the scrolling list. `Alt+↓` moves focus to the list, `Alt+↑` or `Shift+Tab` returns to the field. A native textarea does not support `aria-expanded`. |
| **Attach / Skills popovers** | `#attach-menu`: `role="menu"` / `role="menuitem"`; `#skills-menu`: `role="dialog"`. Escape closes and restores focus to trigger. |
| **Turn** | `<article>` labelled by its question; reply `role="group"` `"Assistant response"`; `<pre tabindex="0">` and `.table-wrap[tabindex="0"][role="region"]` for keyboard scrolling. |
| **Copy buttons** | Keep the accessible name and focus stable during repeated activations. The check mark and text feedback occupy the same space as the resting state. |
| **Jump to latest** | The button sits outside the scrollable feed, names its target with `aria-controls="feed"` and keeps its accessible name in the compact bar. |
| **Steps** | Native `<details>` / `<summary>` (preserving DOM node and `dataset.touched` across snapshots); running summary changes should announce politely. |
| **Citations & preview card** | Citation links use `aria-describedby` pointing to one shared `#cite-card` (`role="tooltip"`, outside links in DOM, zero interactive children, plain text only). Must meet **WCAG 1.4.13** (dismissible via `Esc`, hoverable without closing, persistent until pointer & focus leave). |
| **Sources pill** | `<button aria-expanded aria-controls>` toggling `.src-panel` in place. |
| **Follow-ups** | Buttons inside a labelled `role="group"` (`"Related"`), populating `#question` + moving focus without auto-sending. |
| **Banners and failure cards** | `#panel-status`, `#update-banner` and `#context-notice` use polite status. `#panel-alert` uses alert. Turn errors use `#answer-updates` and an inline action. A missing key reveals Add API key while the focus stays in the editor. |
| **Voice dock** | `<section>` with localized `aria-label`; where a button shows only its icon (`≤ 540 px`), its text is hidden visually, never with `display: none`, and repeated in `title`; phase transitions announced politely; rolling captions and timers are **never** `aria-live`. |
| **Settings & modals** | Native `<dialog>` trapping focus and restoring focus to the trigger (falling back to `#question` if detached/hidden). Tabs implement `tablist` / `tab` / `tabpanel` (`←`/`→`/`Home`/`End`). A native section selector replaces the tabs at 680 CSS px and below or with enlarged text. Switches use `<input type="checkbox" role="switch">`; use labelled native dialogs with a description. Start on Cancel or Keep editing. Put Discard last in the tab order. |

---

## 3. Live Announcements & Focus Rules

- **Live announcements** — `#answer-updates` announces distinct transitions, including search, waits, stops, voice phases and input limits. Announce completion once, with an F6 hint. Use the native ATK notification when available on Linux and the document status as fallback. Never announce streaming deltas token by token.
- **Reading** — F6 or Read answer moves focus to the answer region upon request. F6 or Escape restores the draft selection and scroll position. Completion leaves the current focus in place.
- **Visible focus (earlier interface; see [the native ring](foundations.md#current-native-tokens)):** Solid `2 px` `--focus` ring with `2 px` offset on every interactive element. `#composer` displays focus on its card (`--primary` border + `--shadow-focus` + transparent `2 px` outline painted as `Highlight` in `forced-colors`) and suppresses the inner textarea's duplicate ring.
- **Focus Not Obscured (WCAG 2.2 SC 2.4.11):** `ui/shell/dock.ts` keeps `.feed` `scroll-padding-block` synced to `--dock-h` so tabbing through citations, code copy buttons, or follow-ups never scrolls a focused control behind the floating dock.
- **Recovering a missing key** — Cancel returns to Add API key. A successful save returns to the pending question with Retry focused. Repeating the request requires explicit activation.
- **Launcher → panel transition:** Keeps focus seamlessly inside `#question`.

---

## 4. Preference Media Queries & Reflow

| Preference / Viewport | Required Behavior (`ui/styles/{tokens,accessibility,responsive}.css`) |
| --- | --- |
| `prefers-reduced-motion: reduce` | All `--dur-*` tokens `0ms`; disables word fade, step shimmer, spinners, and voice-pill pulse; visualizer throttles to ~4.5 Hz. |
| `prefers-reduced-transparency: reduce` | Glass surfaces fall back to opaque `--layer` with no `backdrop-filter`. |
| `prefers-contrast: more` | Stronger `--border`, `--control-subtle`, `--control`, `--muted`, `--raised-hover` in both themes. |
| `forced-colors: active` | `ButtonText` borders on cards/controls/menus/preview; `Highlight` on selected/pressed/composer focus; `CanvasText` on shimmer; full opacity on streamed words. |
| `prefers-color-scheme` | Follows OS light/dark when General → Appearance is `System`. |
| **Text size** | General offers three persisted text scales and a reset. The normal scale starts at 12 px for text. Page zoom remains independent. |
| **Targets & reflow** | Hit targets ≥ `24 px` minimum (WCAG 2.2 SC 2.5.8; `30–36 px` on primary/toolbar actions). Zero horizontal overflow or clipped focus rings at `420 × 350` in Spanish and at 200% zoom (`352 × 260` CSS px, where the dock exits float mode and F6 gives the answer the full reading area). |
