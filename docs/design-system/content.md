# Content & Localization

Canonical string catalogs live in [`locales/en.json`](../../locales/en.json) and [`locales/es.json`](../../locales/es.json) (774 keys each). Exact key and `{placeholder}` parity is enforced automatically by `catalogs_have_exact_key_and_placeholder_parity` in [`crates/velt-core/src/locale.rs`](../../crates/velt-core/src/locale.rs).

---

## 1. Voice & Tone

- Speak **plainly, briefly, and in the second person**. Velt is a tool, not a character: no persona name, no avatars, no exclamation marks, no emoji in UI chrome, no marketing adjectives.
- Spanish uses informal *tú* consistently (matching `locales/es.json`, e.g., `"Escribe una pregunta o pega una captura…"`).

---

## 2. Copy Rules

- **Sentence case, verb first, concise:** Action buttons are one to three words (`Send`, `Attach`, `Search`, `New chat`, `Retry`, `Edit connection`, `Answer without search`). Never use `Click here`, `OK`, or `Submit`.
- **Progress states:** Present participle ending with the single ellipsis character `…` (U+2026), never three ASCII dots (`Writing the answer…`, `Searching the web with Brave…`). A step shows this text while it runs and its receipt only when it ends.
- **Receipts:** Past tense and compact (`Worked for 4.2 s · Searched the web · read 2 sources`).
- **Failures:** State **what happened → what was kept → what to do next** (`Connection lost` · `The partial answer is kept. Your question is still in the composer.` · `Retry`). Prefer specific `error.*` keys over generic fallbacks.
- **Shortcut hints:** Pair action and chord with a middle dot (`New chat · Ctrl+N`) and always display the binding the desktop actually registered.
- **Placeholders:** Teach the next action directly (`Ask anything · @ adds context · / runs a skill`).
- **Plurals & numbers:** Always use explicit `*_one` / `*_many` catalog keys picked by the caller — never `source(s)`. Format decimal timings per active language via `Intl.NumberFormat` (`4.2 s` EN / `4,2 s` ES) and large counts with `formatCount()` (`26,320` EN / `26.320` ES).
- **Identifiers & proper nouns:** Show user-entered names verbatim (`Work gateway`), provider names as branded (`Brave Search`, `Serper.dev`), and keep slash commands (`/new`, `/voice`) and skill slugs (`/release-notes`) untranslated while translating their descriptions.
- **Spanish expansion budget (~30% longer):** Every single-line toolbar control must have an icon-only narrow fallback retaining its full localized `aria-label` and `title`.

---

## 3. Keycaps & Modifiers

- Always format modifier chords through `displayShortcut()` (`ui/lib/dom.ts`) so macOS shows platform keys and Spanish renders `Mayús` for `Shift` (`key.shift`).
- Symbols (`↵`, `⇧`, `↑`, `↓`, `@`, `/`) are language-neutral; pair each keycap hint with its localized `key.*` string.
