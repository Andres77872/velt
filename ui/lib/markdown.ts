import DOMPurify from "dompurify";
import { Marked } from "marked";
import type { Token, Tokens, TokensList } from "marked";
import { copyContent, escape } from "./dom";
import { t } from "./i18n";
import type { Citation, Turn } from "../types";

const markdownEngine = new Marked();
markdownEngine.use({
  renderer: {
    heading({ tokens, depth }: Tokens.Heading): string {
      const level = Math.min(6, depth + 2);
      return `<h${level}>${this.parser.parseInline(tokens)}</h${level}>\n`;
    },
    link({ href, tokens }: Tokens.Link): string {
      const label = this.parser.parseInline(tokens);
      const url = typeof href === "string" ? href.trim() : "";
      if (!/^https?:\/\//i.test(url)) return label;
      const escaped = escape(url);
      if (label.trim() === escaped || label.trim() === url) return escaped;
      return `${label} (${escaped})`;
    },
    // The sanitizer drops form controls, so a task box is text.
    checkbox({ checked }: Tokens.Checkbox): string {
      return checked ? "☑" : "☐";
    },
  },
});

const ALLOWED_MD_TAGS = [
  "p", "br", "strong", "em", "del", "ul", "ol", "li", "pre", "code",
  "blockquote", "hr", "h3", "h4", "h5", "h6", "table", "thead", "tbody", "tr", "th", "td",
];

interface RenderedBlock {
  raw: string;
  node: HTMLDivElement;
}

const blockCache = new WeakMap<HTMLElement, RenderedBlock[]>();

/** Fade length for new words (matches --dur-slow). */
const FADE_MS = 320;
/** Token types whose words fade in; code blocks, tables and the like appear complete. */
const PROSE_TOKENS = new Set(["paragraph", "text", "heading", "list", "blockquote"]);

interface FadeState {
  /** Index of the streaming (last) block these timestamps belong to. */
  index: number;
  /** When each word of that block was first shown. */
  born: number[];
}

const fadeStates = new WeakMap<HTMLElement, FadeState>();

function proseTextNodes(block: HTMLElement): Text[] {
  const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT, {
    acceptNode: (node) => node.parentElement?.closest("pre, code, .code-block, .table-wrap")
      ? NodeFilter.FILTER_REJECT
      : NodeFilter.FILTER_ACCEPT,
  });
  const nodes: Text[] = [];
  while (walker.nextNode()) nodes.push(walker.currentNode as Text);
  return nodes;
}

function countWords(block: HTMLElement) {
  let count = 0;
  for (const text of proseTextNodes(block)) count += text.data.match(/\S+/g)?.length ?? 0;
  return count;
}

/**
 * The renderer rebuilds the streaming block on every delta, so a word's fade can't live in the DOM.
 * Each word keeps the time it was first shown; after a rebuild, words younger than FADE_MS are wrapped
 * again with a negative delay so their fade continues where it was. Runs after DOMPurify, on text nodes.
 */
function fadeNewWords(block: HTMLElement, state: FadeState, now: number) {
  const nodes = proseTextNodes(block);
  let total = 0;
  for (const text of nodes) total += text.data.match(/\S+/g)?.length ?? 0;
  for (let word = state.born.length; word < total; word += 1) state.born.push(now);
  state.born.length = Math.min(state.born.length, total);
  const first = state.born.findIndex((born) => now - born < FADE_MS);
  if (first < 0) return;
  let index = 0;
  for (const text of nodes) {
    const parts = text.data.split(/(\s+)/);
    const words = parts.filter((part) => part && !/^\s+$/.test(part)).length;
    if (index + words <= first) {
      index += words;
      continue;
    }
    const fragment = document.createDocumentFragment();
    for (const part of parts) {
      if (!part) continue;
      if (/^\s+$/.test(part)) {
        fragment.append(part);
        continue;
      }
      if (index >= first) {
        const span = document.createElement("span");
        span.className = "fresh";
        span.textContent = part;
        const age = now - state.born[index];
        if (age > 0) span.style.animationDelay = `-${Math.round(age)}ms`;
        fragment.append(span);
      } else {
        fragment.append(part);
      }
      index += 1;
    }
    text.replaceWith(fragment);
  }
}

function unwrapFresh(container: HTMLElement) {
  const spans = container.querySelectorAll(".fresh");
  if (!spans.length) return;
  for (const span of spans) span.replaceWith(...span.childNodes);
  container.normalize();
}

export function renderSanitizedNotes(markdown: string): string {
  const html = markdownEngine.parse(markdown) as string;
  return DOMPurify.sanitize(html, { ALLOWED_TAGS: ALLOWED_MD_TAGS, ALLOWED_ATTR: [] });
}

function makeCitation(turn: Turn, source: Citation) {
  const link = document.createElement("a");
  link.href = source.url;
  link.dataset.action = "citation";
  link.dataset.turn = turn.id;
  link.dataset.id = source.id;
  link.textContent = source.id.replace(/^S/i, "");
  link.setAttribute("aria-label", `${link.textContent} · ${t("app.source_link", { id: source.id, title: source.title })}`);
  link.className = "citation";
  return link;
}

function hasSelectionInside(node: Node): boolean {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return false;
  return selection.containsNode(node, true);
}

/**
 * Puts back the first number of each ordered list and the alignment of each table column. Both come
 * from the parsed Markdown and are set through the DOM, so the sanitizer still lets no attribute in.
 */
function restoreLayout(block: HTMLElement, tokens: TokensList) {
  const starts: number[] = [];
  const aligns: Tokens.Table["align"][] = [];
  void markdownEngine.walkTokens(tokens, (token) => {
    if (token.type === "list" && token.ordered) starts.push(token.start === "" ? 1 : token.start);
    else if (token.type === "table") aligns.push(token.align);
  });
  const lists = block.querySelectorAll("ol");
  const tables = block.querySelectorAll("table");
  // Raw HTML can add lists or tables of its own. Then nothing tells which is which, so leave them be.
  if (lists.length === starts.length) {
    lists.forEach((list, index) => {
      if (starts[index] !== 1) list.start = starts[index];
    });
  }
  if (tables.length === aligns.length) {
    tables.forEach((table, index) => {
      for (const row of table.rows) {
        for (const cell of row.cells) {
          const align = aligns[index][cell.cellIndex];
          if (align === "center" || align === "right") cell.classList.add(`align-${align}`);
        }
      }
    });
  }
}

function renderBlockNode(token: Token, links: TokensList["links"], turn: Turn, withCitations: boolean): HTMLDivElement {
  const block = document.createElement("div");
  block.className = "md-block";
  const single = Object.assign([token], { links }) as TokensList;
  const html = markdownEngine.parser(single);
  block.innerHTML = DOMPurify.sanitize(html, {
    ALLOWED_TAGS: ALLOWED_MD_TAGS,
    ALLOWED_ATTR: [],
  });
  restoreLayout(block, single);
  if (withCitations && turn.citations.length) {
    const sources = new Map(turn.citations.map((item) => [item.id, item]));
    const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
    const textNodes: Text[] = [];
    while (walker.nextNode()) textNodes.push(walker.currentNode as Text);
    for (const text of textNodes) {
      if (text.parentElement?.closest("pre, code")) continue;
      const matches = [...text.data.matchAll(/\[(S\d+)\]/g)].filter((match) => sources.has(match[1]));
      if (!matches.length) continue;
      const fragments = document.createDocumentFragment();
      let offset = 0;
      for (const match of matches) {
        fragments.append(text.data.slice(offset, match.index), makeCitation(turn, sources.get(match[1])!));
        offset = match.index! + match[0].length;
      }
      fragments.append(text.data.slice(offset));
      text.replaceWith(fragments);
    }
  }
  const fenceLang = token.type === "code" && typeof token.lang === "string"
    ? token.lang.trim().split(/\s+/)[0] ?? ""
    : "";
  for (const pre of block.querySelectorAll("pre")) {
    const wrapper = document.createElement("div");
    wrapper.className = "code-block";
    const head = document.createElement("div");
    head.className = "code-head";
    const lang = document.createElement("span");
    lang.className = "code-lang";
    lang.textContent = fenceLang;
    const button = document.createElement("button");
    button.type = "button";
    button.className = "quiet code-copy";
    button.dataset.action = "copy-code";
    button.setAttribute("aria-label", t("app.copy_code"));
    button.title = t("app.copy_code");
    button.innerHTML = copyContent(t("app.copy"));
    head.append(lang, button);
    pre.tabIndex = 0;
    pre.setAttribute("aria-label", t("app.code_block"));
    pre.before(wrapper);
    wrapper.append(head, pre);
  }
  for (const table of block.querySelectorAll("table")) {
    const wrap = document.createElement("div");
    wrap.className = "table-wrap";
    wrap.tabIndex = 0;
    wrap.setAttribute("role", "region");
    wrap.setAttribute("aria-label", t("app.table_region"));
    table.before(wrap);
    wrap.append(table);
  }
  return block;
}

/**
 * Renders the answer block by block, keeping unchanged blocks' nodes. `fade` is set only for live
 * stream deltas: the completion rebuild, forced renders and snapshot re-renders never fade.
 */
export function syncAnswerBlocks(container: HTMLElement, turn: Turn, streaming: boolean, force = false, fade = false) {
  const withCitations = !streaming && turn.citations.length > 0;
  let source = turn.answer;
  if (withCitations) {
    const chars = Array.from(turn.answer);
    const inline = turn.citations.filter((item) => item.end !== null)
      .sort((a, b) => b.end! - a.end!);
    for (const item of inline) {
      if (item.end! >= 0 && item.end! <= chars.length) {
        chars.splice(item.end!, 0, ` [${item.id}]`);
      }
    }
    source = chars.join("");
  }
  container.classList.toggle("streaming", streaming);
  if (!source) {
    blockCache.delete(container);
    fadeStates.delete(container);
    container.replaceChildren();
    return;
  }
  const now = performance.now();
  const lexed = markdownEngine.lexer(source);
  const tokens = lexed.filter((token) => token.type !== "space");
  const prev = force ? [] : (blockCache.get(container) ?? []);
  if (force) container.replaceChildren();
  const next: RenderedBlock[] = [];
  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i];
    const existing = prev[i];
    const key = withCitations ? `final:${token.raw}` : token.raw;
    if (existing && existing.raw === key) {
      next.push(existing);
      continue;
    }
    if (streaming && existing && hasSelectionInside(existing.node)) {
      next.push(existing);
      continue;
    }
    const node = renderBlockNode(token, lexed.links, turn, withCitations);
    const isLast = i === tokens.length - 1;
    if (streaming && isLast) {
      const previous = fadeStates.get(container);
      const state = previous && previous.index === i ? previous : { index: i, born: [] };
      if (fade && PROSE_TOKENS.has(token.type)) fadeNewWords(node, state, now);
      else state.born = new Array<number>(countWords(node)).fill(0);
      fadeStates.set(container, state);
    }
    if (existing) existing.node.replaceWith(node);
    else container.append(node);
    next.push({ raw: key, node });
  }
  for (let i = tokens.length; i < prev.length; i += 1) {
    prev[i].node.remove();
  }
  blockCache.set(container, next);
  if (!streaming) {
    fadeStates.delete(container);
    unwrapFresh(container);
  }
}
