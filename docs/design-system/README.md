# Velt Design System · Variant C (Polished)

Living visual and interaction specification for Velt's floating panel (`ui/styles/tokens.css`, `ui/styles/*.css`, `ui/assets/fonts/`).

**One sentence:** a calm graphite window that opens as a compact launcher, takes context on purpose (`@`, `/`, clipboard offer), shows agent work while it runs and folds it into a receipt, keeps evidence in the reading flow, and never makes the reader chase streaming text.

---

## Documents

| File | Covers |
| --- | --- |
| [foundations.md](foundations.md) | Color tokens (dark, light, increased contrast) & WCAG 2 contrast proofs, Geist / Geist Mono typography & CSP bundling, window geometry, container queries, spacing/radii/concentricity, elevation/glass rules, and motion/streaming-fade invariants. |
| [components.md](components.md) | Shipped component anatomy, states, tokens, and interaction Do/Don't rules mapped to real `ui/` modules. |
| [content.md](content.md) | Voice & tone, copy rules, keycap labels, and EN/ES localization guidelines. |
| [accessibility.md](accessibility.md) | WCAG 2.2 AA target, ARIA/semantics contract, live announcements, focus rules (SC 2.4.11 & 1.4.13), and preference media queries. |

Canonical runtime token and font files live in the codebase itself:
- **CSS tokens:** [`ui/styles/tokens.css`](../../ui/styles/tokens.css)
- **Fonts & license:** [`ui/assets/fonts/`](../../ui/assets/fonts/) (`geist-latin-wght-normal.woff2`, `geist-mono-latin-wght-normal.woff2`, `OFL.txt`)
- **Engineering architecture & full keyboard contract:** [Frontend & UX Architecture](../wiki/architecture/frontend-and-ux.md)
- **Open design-system & a11y bugs / QA checklist:** [Open Backlog & Deferred Blueprints](../wiki/roadmap/backlog-and-deferred.md#5-minor-open-uiux-design-system-and-accessibility-items)

---

## The Seven Principles

1. **Quick entry first.** The global shortcut (`Ctrl+Shift+Space`) opens a compact launcher when empty; sending grows the same window into the conversation and keeps follow-ups in place.
2. **Context on purpose.** `@` adds context, `/` runs skills and commands, the clipboard is offered via non-intrusive metadata probes (never read before user action), and web search is a visible toggle in the composer.
3. **Show the work, then fold it.** Agent steps stream open while running and collapse into a one-line timing receipt on completion.
4. **Evidence in the reading flow.** Numbered citations open a preview card on hover/focus, a sources pill sits beside answer actions, and opt-in follow-ups sit below the latest answer.
5. **Reading stays put.** A new question pins near the top (`12 px`), its answer grows into reserved space below, the feed follows only at the live edge (`< 64 px`), and only newly streamed prose words fade in.
6. **Calm chrome.** Fewer borders and icons; structure comes from spacing and surface steps; glass (`--glass` + blur) is reserved strictly for floating layers over a solid `--surface` fade; nested corners are concentric.
7. **Accessible by construction.** Every text and control token pair passes WCAG 2 AA in dark and light; every pattern works by keyboard and honors `prefers-reduced-motion`, `prefers-reduced-transparency`, `prefers-contrast: more`, and `forced-colors: active`.

---

## Explicit Non-Goals

- **No conversation history sidebar** (Velt is a temporary-session assistant; see deferred SQLite blueprint in [Backlog](../wiki/roadmap/backlog-and-deferred.md#2-sqlite-saved-conversation-history-deferred-blueprint)).
- **No avatars, personas, emoji chrome, or blue-to-purple gradients.**
- **No translucent whole window** (the Tauri window stays opaque; glass applies only to in-window floating layers).
- **No raw chain-of-thought dumps** (steps show concise actions and timings).

---

## Inherited Invariants

All UI changes must preserve Velt's core invariants ([Frontend & UX Architecture](../wiki/architecture/frontend-and-ux.md), [Security & Secrets](../wiki/guides/security-and-secrets.md)):
- Route-bound credentials and strict sanitization (`DOMPurify`, `ALLOWED_ATTR: []`).
- Strict CSP (`style-src 'self'`, zero inline `style="..."` attributes in `ui/**/*.ts`, enforced by `scripts/check.{sh,ps1}`).
- Stable completed-turn DOM nodes while newer turns stream, and draft preservation across errors/hide/settings.
- Full EN/ES catalog parity (`locales/{en,es}.json`, enforced by `crates/velt-core/src/locale.rs`).
- Honoring `prefers-contrast: more`, `prefers-reduced-motion: reduce`, `prefers-reduced-transparency: reduce`, and `forced-colors: active`.
