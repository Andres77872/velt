# Foundations: Color, Typography, Layout & Motion

The native palette, type scale and controls are defined in [style.rs](../../native/src/style.rs). Velt follows the system appearance unless the user selects a fixed theme.

## Current native tokens

`Palette` in [style.rs](../../native/src/style.rs) is the only place that names colors.

| Token | Dark | Light | Role |
| --- | --- | --- | --- |
| `surface` | `#161719` | `#fafafa` | Window ground |
| `layer` | `#1e1f22` | `#ffffff` | Editor, menus, dialogs and grouped rows |
| `raised` | `#2a2b2f` | `#efeff1` | Question bubble, secondary buttons and the highlighted row |
| `hover` | `#303236` | `#e6e6e9` | Pointer feedback |
| `tint` | `#1b2a40` | `#e3edfb` | An option that is on, always with a label or icon |
| `border` | `#2c2d31` | `#e2e2e5` | Decorative hairlines (1.2–1.3:1). Never the only boundary of a control |
| `control` | `#75777d` | `#83858b` | Boundary of fields, switches and the focused editor |
| `text` | `#ececee` | `#1a1b1e` | Body copy and titles |
| `muted` | `#a6a8ae` | `#5d5f66` | Secondary copy and resting icons |
| `accent` | `#86b8fb` | `#1558b0` | Links, active icons and the focus ring |
| `primary` | `#4f95f5` | `#1c66cf` | Ground of the recommended action |
| `ink` | `#06101f` | `#ffffff` | Label on `primary` and on a destructive button |
| `warn` | `#eec27a` | `#8f5400` | Missing key and other warnings |
| `bad` | `#f58f86` | `#b3302b` | Errors, recording, hang up and permanent removal |
| `well` | `#331e1e` | `#fdeeec` | Ground of failure messages |
| `ok` | `#6bcfab` | `#0b6e4f` | Readiness |

Contrast calculated with the WCAG 2 formula on `surface`, `layer`, `raised`, `hover` and `tint`:

| Pair | Dark | Light | Minimum |
| --- | --- | --- | --- |
| `text` | 10.89–15.20 | 13.83–17.22 | 4.5 |
| `muted` | 5.40–7.55 | 5.12–6.37 | 4.5 |
| `accent` | 6.28–8.77 | 5.52–6.87 | 4.5 |
| `warn` | 7.73–10.79 | 4.91–6.11 | 4.5 |
| `bad` | 5.60–7.82 | 5.00–6.22 | 4.5 |
| `ok` | 6.81–9.51 | 5.02–6.25 | 4.5 |
| `ink` on `primary` | 6.31 | 5.45 | 4.5 |
| `ink` on `bad` | 8.31 | 6.22 | 4.5 |
| `control` on `surface` and `layer` | 3.68–4.01 | 3.53–3.69 | 3 |

- **Type.** Geist for the interface and Geist Mono for code. Controls use 13 px medium and captions 12 px. Text preferences and zoom scale both the text and the control sizes.
- **Shape.** Controls are 32 px high with a radius of 8. Boxed rows, menus and notices are rounder, and the client-decorated window uses 14.
- **Elevation.** Only menus and dialogs cast a shadow. The conversation, the editor and the settings stay flat.
- **Focus.** A 2 px `accent` ring sits inside the control so it never moves the layout. Filled buttons draw it in `ink` two pixels from the edge.

## Original design targets

> The sections below document the earlier web interface. Their CSS examples and contrast calculations are kept for reference. The [native implementation](../wiki/architecture/frontend-and-ux.md) uses GPUI layout and events. Verify contrast and scaling on the rendered controls when changing a token.

---

## 1. Color & Theme Model

- **Two themes** built from one graphite neutral hue (OKLCH hue `265`, chroma `0.004–0.014`) and one blue (`256–258`), stored as hex because Vite targets `["safari15", "chrome105"]` (pre-`oklch()`).
- **Dark is the default** (`:root, [data-theme="dark"]`). Light applies under `@media (prefers-color-scheme: light)` when `data-theme` is unset (`system`), or explicitly via `<html data-theme="light">` (`ui/shell/theme.ts` syncs General → Appearance with the native Tauri window theme and background color).

### Color Tokens

| Token | Dark | Light | Role |
| --- | --- | --- | --- |
| `--surface` | `#111315` | `#f6f7f9` | Window ground (feed, ready screen, title bar, dock fade). |
| `--bar` | `#141619` | `#f3f4f7` | Code blocks, settings rows, secondary recessed surfaces. |
| `--layer` | `#1b1c20` | `#fefeff` | Opaque elevated surfaces (dialogs, citation preview, source panel, reduced-transparency glass fallback). |
| `--raised` | `#25282d` | `#ebedf0` | Question bubble, inline code, tab track, Stop button, count badges. |
| `--raised-hover` | `#2f3238` | `#e2e5e9` | Hover fill for buttons, menu rows, and list rows. |
| `--selected` | `#1f324d` | `#ddebfe` | Active toggle/selection fill (Search on, selected menu/connection, citation chip, chosen mode card). Always paired with `--accent` text or `--focus` ring. |
| `--border` | `#2f3236` | `#dcdee2` | **Decorative hairlines only** (< 3:1): window frame, dividers, source panel, follow-up separators. Never the sole boundary of an interactive control. |
| `--control-subtle` | `#757980` | `#83868e` | Quiet control boundaries (≥ 3:1): composer at rest, chips, keycaps, dashed clipboard offer, mode cards. |
| `--control` | `#8d9198` | `#6f737c` | Prominent control boundaries (≥ 3:1): text fields, selects, secondary buttons, Stop button. |
| `--text` | `#f2f3f6` | `#17191e` | Body copy and titles (≥ 4.5:1 on every surface, raised, selected, error-surface, and composited glass). |
| `--muted` | `#b7bbc1` | `#5c6069` | Secondary copy: placeholders, steps receipt, hosts, timings, captions, footer (≥ 4.5:1 everywhere). |
| `--accent` | `#8ec1ff` | `#145ec1` | Meaning in text & icons: links, citation numbers, active step icon, selected labels, copied feedback. |
| `--accent-ink` | `#0b1a31` | `#ffffff` | Text on an `--accent` fill and `::selection`. |
| `--primary` | `#569fff` | `#1069da` | Fill for the single primary action per view (Send, Save, New connection), brand tile, active citation. |
| `--on-primary` | `#050f20` | `#ffffff` | Label and icon on `--primary` (dark ink in dark theme, never white). |
| `--focus` | `#8ec1ff` | `#1069da` | Solid `2 px` keyboard focus ring (`2 px` offset; ≥ 3:1 on all grounds). |
| `--ok` | `#6ee0b8` | `#0b7252` | Readiness (`Ready`, `Key saved`). Always paired with text or icon. |
| `--warn` | `#f7c97b` | `#9a5a00` | Warning chrome (missing key, muted mic, PTT cancel zone, unsigned-OS manual update banner). |
| `--bad` | `#fb9890` | `#ba2b28` | Errors, active recording, destructive actions. |
| `--error-surface` | `#341b1b` | `#ffefed` | Ground of failure cards and `#panel-alert`. |
| `--scrim` | `#0102039e` | `#14161b47` | Modal backdrop behind Settings, confirmations, `AppMessage`, and lightbox. |
| `--glass` | `#1b1c20cc` | `#fefeffcc` | Floating composer, voice dock, and sibling composer menus (`80%` opaque so text stays ≥ 15:1 even without blur). |

### WCAG 2 Contrast Proof Summary

All values computed via WCAG 2 relative luminance ("glass" = `--glass` composited over `--surface`):

- **Text (target ≥ 4.5:1):** `--text` (`11.58–16.78` dark / `13.92–17.45` light), `--muted` (`6.72–9.66` / `5.22–6.25`), `--accent` (`6.87–9.95` / `4.89–6.13`), `--on-primary` on `--primary` (`7.12` / `5.18`), `--accent-ink` on `--accent` (`9.30` / `6.17`), `--ok` (`8.03–11.54` / `4.91–5.88`), `--warn` (`8.38–12.05` / `4.53–5.43`), `--bad` (`7.58–8.86` / `5.43–6.01`).
- **Non-text boundaries & fills (target ≥ 3.0:1):** `--control-subtle` (`3.89–4.26` dark / `3.31–3.61` light), `--control` (`4.67–5.88` / `4.05–4.71`), `--focus` (`6.92–9.95` / `4.29–5.14`), `--primary` (`6.32–6.92` / `4.71–5.14`).
- **`@media (prefers-contrast: more)` overrides:**
  - Dark: `--border: #70747c` (≥ 3.63:1), `--control-subtle: #a3a7ae` (≥ 7.05:1), `--control: #bcc0c6` (≥ 9.32:1), `--muted: #d3d6db` (≥ 10.15:1), `--raised-hover: #3a3d44`.
  - Light: `--border: #80848c` (≥ 3.50:1), `--control-subtle: #5d626b` (≥ 5.72:1), `--control: #4c5059` (≥ 7.54:1), `--muted: #383c43` (≥ 9.45:1), `--raised-hover: #dcdee3`.
- **Transient exemptions:** Streamed words during their `320 ms` fade-in (disabled under reduced motion) and disabled controls (`50%` opacity).
- **Color Don'ts:** Don't add per-component color tokens; don't put text on `--border`/`--control*` fills; never rely on hue alone for status; never place text on `--glass` without the `--surface` fade underneath.

---

## 2. Typography

| Role | Family & Fallback | Shipped Asset (`ui/assets/fonts/`) |
| --- | --- | --- |
| **Interface & prose** (`--font-sans`) | `Geist`, `-apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif` | `geist-latin-wght-normal.woff2` (29 KB, variable 100–900, Latin + ES diacritics, OFL) |
| **Code, keycaps, hosts, timings** (`--font-mono`) | `"Geist Mono"`, `ui-monospace, SFMono-Regular, Consolas, monospace` | `geist-mono-latin-wght-normal.woff2` (23 KB, variable 100–900, OFL) |

> [!IMPORTANT]
> **CSP & Vite bundling invariant:** `tauri.conf.json` enforces `default-src 'self'` with no `font-src`, so external fonts and `data:` font URIs are blocked. Both `.woff2` files stay above Vite's default `4 KB` `assetsInlineLimit` and are emitted as hashed local files. **Never raise `build.assetsInlineLimit` above 23 KB.**

### Type scale

Standard, Large and Extra large use 87.5%, 100% and 112.5% of the browser base font size. With the usual 16 px base this gives a root of 14, 16 or 18 px. The table gives approximate sizes in Standard. Text preferences persist independently of page zoom.

| Variable | Size / Line | Weight | Tracking | Use |
| --- | --- | :---: | :---: | --- |
| `--text-display` | `26px / 32px` | `600` | `-0.03em` (`--tracking-display`) | Ready-screen and first-run heading |
| `--text-title` | `15px / 20px` | `600` | `-0.01em` (`--tracking-title`) | Dialog titles, wordmark, card titles |
| `--text-input` | `16px / 24px` | `400` | `0` | Composer text (`17px` ready, `18px` launcher) |
| `--text-body` | `15px / 24px` | `400` | `-0.003em` (`--tracking-body`) | Questions & Markdown prose (max `72ch` `--measure`) |
| `--text-ui` | `13px / 20px` | `500` | `0` | Buttons, chips, list rows |
| `--text-label` | `12px / 16px` | `500` | `0` | Form labels, step list, source titles |
| `--text-caption` | `12px / 16px` | `400` | `0` | Hosts, timings, footer |
| `--text-kbd` | `12px / 16px` | `500` | `0` | Keycaps and shortcut hints (Geist Mono) |
| `--text-code` | `13px / 20px` | `400` | `0` | Code blocks and inline code (Geist Mono) |

**Rules:** Sentence case everywhere; answer headings down-leveled to `h3` (`18px`)–`h6` (`15px --muted`); `font-variant-numeric: tabular-nums` on timers and step timings; single-line chips/pickers truncate with ellipsis and expose full text via `title`.

---

## 3. Space, Shape, Layout & Elevation

### Window Geometry & Breakpoints
- **Window sizes (`tauri.conf.json`, `ui/shell/window.ts`):** Panel default `704 × 520` (`--window-w` / `--window-h`), minimum `420 × 350` (`--window-min-w` / `--window-min-h`). In **launcher mode** (`data-state="launcher"`), `window.ts` temporarily lowers minimum height, locks resizing, and sizes dynamically to measured `dockHeight()`.
- **Dynamic dock clearance (`--dock-h`):** `ui/shell/dock.ts::observeDock` measures the floating dock via `ResizeObserver` and writes `--dock-h` (fallback `140px`). `.feed` sets `padding-bottom: calc(var(--dock-h) + 28px)` and matching `scroll-padding-block` so focused elements never hide behind the dock (WCAG 2.2 SC 2.4.11).
- **Responsive layout** uses both panel width and viewport media queries in `ui/styles/responsive.css`.
  - At 540 CSS px the header shortens secondary labels. At 440 CSS px the model gains a dedicated row. An enlarged type scale can also trigger compact navigation.
  - At 320 CSS px of height or less the header shrinks to 36 px, the composer joins normal flow and the chat footer hides. F6 gives the available height to reading. At 200% zoom, a 640 × 520 window provides 320 × 260 CSS px.

### Scales & Concentric Corners
- **Spacing (`4 px` grid + `2 px`/`6 px` dense steps):** `--space-2`, `4`, `6`, `8`, `12`, `16`, `20`, `24`, `32`, `40`.
- **Control sizes:** `--bar-h: 48px`, `--control-h: 32px`, `--control-h-lg: 36px`, `--target-min: 24px` (WCAG 2.2 SC 2.5.8), `--measure: 72ch`.
- **Radii & concentricity (`inner = outer − gap`):** `--radius-4` (inline code, tags), `--radius-6` (keycaps, footer mode pill), `--radius-8` (brand tile, thumbnails), `--radius-12` (buttons, chips, code blocks, settings rows, citation preview, tab track), `--radius-16` (popovers/menus with `11px` rows at `5px` inset, question bubble, source panel), `--radius-20` (composer with `12px` controls at `8px` inset, voice dock, dialogs, drop overlay), `--radius-pill` (`999px` for Send/Voice Call, citations, sources pill, model pill, dots, badges).

### Elevation, Shadows & Glass Rules
- **Surface steps first, shadows only for floating layers:**
  - `--shadow-raised`: composer, voice dock, selected settings tab (`z-index: 2`).
  - `--shadow`: popovers, citation preview, drop card (`z-index: 6`).
  - `--shadow-dialog`: Settings, confirmation, `AppMessage`, lightbox (`z-index: 8`, over `--scrim`).
  - `--shadow-focus`: composer focus ring glow (`--primary` border + soft halo + transparent `2px` outline for `forced-colors`).
- **Glass rules:**
  - Use `--glass` + `backdrop-filter: blur(16px) saturate(140%)` **only** on `#composer`, `#voice-dock`, and composer menus, always above the `--surface` gradient fade. Never behind prose or on dialogs.
  - **Sibling DOM invariant:** Floating composer menus (`#attach-menu`, `#skills-menu`, `#cmd-menu`) must remain siblings of `#composer` inside `.composer-slot` (`ui/shell/template.ts`) — nesting one `backdrop-filter` inside another prevents the conversation behind the composer from blurring.
  - Under `prefers-reduced-transparency: reduce`, all glass surfaces switch to opaque `--layer` with no blur.

---

## 4. Motion & Streaming Text

### Tokens (`ui/styles/tokens.css`)
- **Durations:** `--dur-instant: 90ms` (hover/press), `--dur-fast: 140ms` (popovers/tooltips/sources), `--dur-base: 220ms` (dialogs, focus glow, new turn, steps caret, voice-dock phase edge), `--dur-slow: 320ms` (word fade, launcher→panel feed fade; nothing slower).
- **Easings:** `--ease-out: cubic-bezier(0.2, 0.8, 0.2, 1)` (arriving), `--ease-in-out: cubic-bezier(0.4, 0, 0.2, 1)` (in-place toggles/tabs), `--ease-in: cubic-bezier(0.4, 0, 1, 1)` (exiting).
- Under `prefers-reduced-motion: reduce`, all duration tokens collapse to `0ms` and animations (spinners, step shimmer, word fade, pulse dot) stop while state transitions still apply.

### Streaming Word-Fade Rules (`ui/lib/markdown.ts`, `ui/features/feed.ts`)
1. Fade **prose words only** (`FADE_MS = 320` in `markdown.ts::fadeNewWords`), tracking previously rendered word counts per block so already-shown text never re-animates on delta rebuilds or snapshot re-renders, and unwrapping spans once finished (`unwrapFresh`).
2. **Never** animate code blocks, tables, citations, or step list items; citations appear on completion when offsets arrive.
3. No blinking streaming caret; no bounce/spring overshoot; keep completed-turn DOM nodes stable while a new turn streams.
4. Only three continuous loops are permitted: busy spinners (`0.9 s`), running-step shimmer (`1.8 s`), and active voice-pill pulse (`1.15 s`).
