import { errorText, escape, icon, prepareModal, required } from "../lib/dom";
import type { IconName } from "../lib/dom";
import { t } from "../lib/i18n";
import { renderSanitizedNotes } from "../lib/markdown";
import { flashCopied } from "./status";

export type AppMessageTone = "info" | "warning";

export type AppMessageBlock =
  | { kind: "paragraph"; text: string; muted?: boolean }
  | { kind: "callout"; tone?: AppMessageTone; title?: string; text: string }
  | { kind: "steps"; heading?: string; items: string[] }
  | {
      kind: "command";
      heading?: string;
      label?: string;
      command: string;
      copyLabel?: string;
      onCopy: (command: string) => Promise<void> | void;
    }
  | {
      kind: "details";
      summary: string;
      text?: string;
      markdown?: string;
    };

export interface AppMessageAction {
  id: string;
  label: string;
  icon?: IconName;
  variant?: "primary" | "secondary" | "quiet";
  closeOnSelect?: boolean;
  onSelect: () => Promise<void> | void;
}

export interface AppMessageOptions {
  /** Optional stable identifier used to deduplicate or close a specific message view. */
  id?: string;
  /** Semantic severity for application-level notices (info or warning only). */
  tone: AppMessageTone;
  /** Short sentence-case title. */
  title: string;
  /** Optional metadata line rendered directly beneath the title. */
  subtitle?: string;
  /** Optional concise lead summary paragraph. */
  summary?: string;
  /** Optional generic content blocks rendered inside the scrollable body. */
  blocks?: AppMessageBlock[];
  /** Optional footer actions rendered alongside the Close control. */
  actions?: AppMessageAction[];
  /** Optional override for the dismiss button label. */
  closeLabel?: string;
  /** Optional override for the tone badge label. */
  badgeLabel?: string;
}

export interface AppMessageHandle {
  readonly id?: string;
  readonly closed: Promise<void>;
  close(): void;
}

interface ActiveMessage {
  id?: string;
  dialog: HTMLDialogElement;
  restoreFocus: HTMLElement | null;
  suppressRestore: boolean;
}

let activeMessage: ActiveMessage | null = null;
let messageSeq = 0;
let openGeneration = 0;

function toneIcon(tone: AppMessageTone): IconName {
  return tone === "warning" ? "triangle-alert" : "info";
}

function defaultBadgeLabel(tone: AppMessageTone): string {
  return t(tone === "warning" ? "app_message.warning" : "app_message.info");
}

function renderBlock(block: AppMessageBlock, index: number): string {
  if (block.kind === "paragraph") {
    const cls = block.muted ? "app-message-paragraph muted" : "app-message-paragraph";
    return `<p class="${cls}">${escape(block.text)}</p>`;
  }
  if (block.kind === "callout") {
    const tone = block.tone ?? "info";
    const titleMarkup = block.title ? `<strong>${escape(block.title)}</strong>` : "";
    return `
      <div class="app-message-callout" data-tone="${tone}">
        <span class="app-message-callout-icon" aria-hidden="true">${icon(toneIcon(tone))}</span>
        <div class="app-message-callout-body">
          ${titleMarkup}
          <p>${escape(block.text)}</p>
        </div>
      </div>`;
  }
  if (block.kind === "steps") {
    const heading = block.heading ? `<h3 class="app-message-section-title">${escape(block.heading)}</h3>` : "";
    const items = block.items
      .map((item, idx) => `<li><span class="app-message-step-num" aria-hidden="true">${idx + 1}</span><span>${escape(item)}</span></li>`)
      .join("");
    return `<section class="app-message-section">${heading}<ol class="app-message-steps">${items}</ol></section>`;
  }
  if (block.kind === "command") {
    const heading = block.heading ? `<h3 class="app-message-section-title">${escape(block.heading)}</h3>` : "";
    const label = block.label ?? t("app_message.command_region");
    const copyLabel = block.copyLabel ?? t("app.copy");
    return `
      <section class="app-message-section">
        ${heading}
        <div class="code-block app-message-command">
          <div class="code-head">
            <span class="code-lang">${escape(label)}</span>
            <button type="button" class="quiet code-copy" data-app-copy="${index}" aria-label="${escape(copyLabel)}" title="${escape(copyLabel)}">${icon("copy")}<span>${escape(copyLabel)}</span></button>
          </div>
          <pre tabindex="0" aria-label="${escape(label)}"><code>${escape(block.command)}</code></pre>
        </div>
      </section>`;
  }
  const bodyHtml = block.markdown !== undefined
    ? `<div class="app-message-details-body answer">${renderSanitizedNotes(block.markdown)}</div>`
    : `<p class="app-message-details-body muted">${escape(block.text ?? "")}</p>`;
  return `
    <details class="release-notes app-message-details">
      <summary>${escape(block.summary)}</summary>
      ${bodyHtml}
    </details>`;
}

function renderActionButton(action: AppMessageAction, index: number, isPrimary: boolean): string {
  const cls = isPrimary ? "primary" : (action.variant === "primary" ? "secondary" : (action.variant ?? "quiet"));
  const glyph = action.icon ? icon(action.icon) : "";
  return `<button type="button" class="${cls}" data-app-action="${index}">${glyph}<span>${escape(action.label)}</span></button>`;
}

/**
 * Displays a compact, generic modal view for application-level warnings or info messages
 * (independent of AI assistant conversations or core features).
 */
export async function showAppMessage(options: AppMessageOptions): Promise<AppMessageHandle> {
  const gen = ++openGeneration;
  const currentTrigger = document.activeElement instanceof HTMLElement && document.activeElement !== document.body
    ? document.activeElement
    : null;
  const restoreFocus = activeMessage ? activeMessage.restoreFocus : currentTrigger;

  await prepareModal();
  if (gen !== openGeneration) {
    return { id: options.id, closed: Promise.resolve(), close() {} };
  }

  if (activeMessage) {
    activeMessage.suppressRestore = true;
    activeMessage.dialog.close();
  }

  const uid = ++messageSeq;
  const closeLabel = options.closeLabel ?? t("app.close");
  const badgeLabel = options.badgeLabel ?? defaultBadgeLabel(options.tone);
  const badgeClass = options.tone === "warning" ? "badge warn" : "badge";
  const blocks = options.blocks ?? [];
  const actions = options.actions ?? [];
  const primaryIndex = actions.findIndex((item) => item.variant === "primary");
  const hasPrimaryAction = primaryIndex >= 0;

  const secondaryActionsHtml = actions
    .map((action, index) => (index === primaryIndex ? "" : renderActionButton(action, index, false)))
    .join("");
  const primaryActionHtml = hasPrimaryAction ? renderActionButton(actions[primaryIndex], primaryIndex, true) : "";
  const closeFooterClass = hasPrimaryAction ? "quiet" : "primary";
  const closeFooterHtml = `<button type="button" class="${closeFooterClass}" data-app-message="close">${escape(closeLabel)}</button>`;

  const blocksHtml = blocks.map((block, index) => renderBlock(block, index)).join("");
  const subtitleHtml = options.subtitle
    ? `<p class="app-message-subtitle">${escape(options.subtitle)}</p>`
    : "";
  const summaryHtml = options.summary
    ? `<p id="app-message-summary-${uid}" class="app-message-summary">${escape(options.summary)}</p>`
    : "";

  const dialog = document.createElement("dialog");
  dialog.className = "app-message";
  dialog.dataset.tone = options.tone;
  if (options.id) dialog.dataset.messageId = options.id;
  dialog.setAttribute("aria-labelledby", `app-message-title-${uid}`);
  if (options.summary) dialog.setAttribute("aria-describedby", `app-message-summary-${uid}`);

  dialog.innerHTML = `
    <div class="app-message-shell">
      <div class="app-message-head">
        <span class="app-message-icon" aria-hidden="true">${icon(toneIcon(options.tone))}</span>
        <div class="app-message-heading">
          <div class="app-message-title-row">
            <h2 id="app-message-title-${uid}">${escape(options.title)}</h2>
            <span class="${badgeClass}">${escape(badgeLabel)}</span>
          </div>
          ${subtitleHtml}
        </div>
        <button type="button" class="icon-button" data-app-message="close" aria-label="${escape(closeLabel)}" title="${escape(closeLabel)}">${icon("x")}</button>
      </div>
      <div class="app-message-body">
        ${summaryHtml}
        ${blocksHtml}
      </div>
      <p class="app-message-status" role="status" aria-atomic="true"></p>
      <div class="app-message-foot">
        ${secondaryActionsHtml}
        ${closeFooterHtml}
        ${primaryActionHtml}
      </div>
    </div>`;

  const entry: ActiveMessage = {
    id: options.id,
    dialog,
    restoreFocus,
    suppressRestore: false,
  };
  activeMessage = entry;

  const statusLine = required<HTMLParagraphElement>(".app-message-status", dialog);
  let statusTimer = 0;
  const setMessageStatus = (text = "", isError = false, autoClearMs = 0) => {
    window.clearTimeout(statusTimer);
    statusLine.textContent = text;
    statusLine.classList.toggle("error", isError);
    statusLine.setAttribute("role", isError ? "alert" : "status");
    if (text && !isError && autoClearMs > 0) {
      statusTimer = window.setTimeout(() => {
        if (dialog.isConnected && statusLine.textContent === text) statusLine.textContent = "";
      }, autoClearMs);
    }
  };

  let runningAction = false;

  dialog.addEventListener("click", (event) => {
    if (event.target === dialog) {
      dialog.close();
      return;
    }
    const target = event.target;
    if (!(target instanceof HTMLElement)) return;

    if (target.closest('[data-app-message="close"]')) {
      dialog.close();
      return;
    }

    const copyBtn = target.closest<HTMLButtonElement>("[data-app-copy]");
    if (copyBtn) {
      const idx = Number(copyBtn.dataset.appCopy);
      const block = blocks[idx];
      if (block && block.kind === "command") {
        void Promise.resolve()
          .then(() => block.onCopy(block.command))
          .then(() => {
            if (!dialog.isConnected) return;
            setMessageStatus(t("app.copied"), false, 2000);
            flashCopied(copyBtn);
          })
          .catch((error) => {
            if (dialog.isConnected) setMessageStatus(errorText(error), true);
          });
      }
      return;
    }

    const actionBtn = target.closest<HTMLButtonElement>("[data-app-action]");
    if (actionBtn) {
      if (runningAction) return;
      const idx = Number(actionBtn.dataset.appAction);
      const action = actions[idx];
      if (!action) return;
      runningAction = true;
      setMessageStatus();
      actionBtn.disabled = true;
      actionBtn.setAttribute("aria-busy", "true");
      void Promise.resolve()
        .then(() => action.onSelect())
        .then(() => {
          if (action.closeOnSelect && dialog.open) dialog.close();
        })
        .catch((error) => {
          if (dialog.isConnected) setMessageStatus(errorText(error), true);
        })
        .finally(() => {
          runningAction = false;
          if (actionBtn.isConnected) {
            actionBtn.disabled = false;
            actionBtn.removeAttribute("aria-busy");
          }
        });
    }
  });

  const closed = new Promise<void>((resolve) => {
    dialog.addEventListener("close", () => {
      window.clearTimeout(statusTimer);
      if (activeMessage === entry) activeMessage = null;
      dialog.remove();
      if (!entry.suppressRestore) {
        if (entry.restoreFocus?.isConnected && entry.restoreFocus.getClientRects().length) {
          entry.restoreFocus.focus();
        } else if (!document.querySelector("dialog[open]")) {
          document.querySelector<HTMLElement>("#question")?.focus();
        }
      }
      resolve();
    }, { once: true });
  });

  document.body.append(dialog);
  dialog.showModal();
  required<HTMLButtonElement>('.app-message-head [data-app-message="close"]', dialog).focus();

  return {
    id: options.id,
    closed,
    close() {
      if (dialog.open) dialog.close();
    },
  };
}

export function closeAppMessage(id?: string) {
  if (!activeMessage) return;
  if (id !== undefined && activeMessage.id !== id) return;
  activeMessage.dialog.close();
}

export function isAppMessageOpen(id?: string): boolean {
  if (!activeMessage || !activeMessage.dialog.open) return false;
  return id === undefined || activeMessage.id === id;
}
