import DOMPurify from "dompurify";
import { Marked } from "marked";
import type { Token, Tokens, TokensList } from "marked";
import { escape, icon } from "./dom";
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
  link.textContent = `[${source.id}]`;
  link.title = source.title;
  link.setAttribute("aria-label", t("app.source_link", { id: source.id, title: source.title }));
  link.className = "citation";
  return link;
}

function hasSelectionInside(node: Node): boolean {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return false;
  return selection.containsNode(node, true);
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
    button.innerHTML = `${icon("copy")}<span>${escape(t("app.copy"))}</span>`;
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

export function syncAnswerBlocks(container: HTMLElement, turn: Turn, streaming: boolean, force = false) {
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
    container.replaceChildren();
    return;
  }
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
    if (existing) existing.node.replaceWith(node);
    else container.append(node);
    next.push({ raw: key, node });
  }
  for (let i = tokens.length; i < prev.length; i += 1) {
    prev[i].node.remove();
  }
  blockCache.set(container, next);
}
