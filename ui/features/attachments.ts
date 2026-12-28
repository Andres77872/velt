import { ipc } from "../ipc/commands";
import { errorKey, errorText, escape, formatBytes, icon, prepareModal, required } from "../lib/dom";
import { formatCount, t } from "../lib/i18n";
import { setStatus, task } from "../shell/status";
import { appState } from "../state/store";
import type { Session } from "../types";
import type { AppContext } from "./context";

let lightboxId = 0;

function isImageFile(file: File): boolean {
  return file.type.startsWith("image/") || /\.(png|jpe?g|webp)$/i.test(file.name);
}

export function createAttachments(ctx: AppContext) {
  function isOtherEditable(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    if (target === ctx.dom.question) return false;
    return Boolean(target.closest("input, textarea, [contenteditable]"));
  }

  function setDropActive(active: boolean) {
    ctx.dom.panelRoot.classList.toggle("drop-active", active);
    required("#drop-overlay").hidden = !active;
  }

  async function openAttachmentPreview(id: string) {
    const item = appState.session.attachments.find((file) => file.id === id);
    if (!item) return;
    const buffer = await ipc.getAttachmentImage(id);
    const bytes = new Uint8Array(buffer);
    const mime = bytes.length >= 2 && bytes[0] === 0x89 && bytes[1] === 0x50 ? "image/png" : "image/jpeg";
    const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
    const trigger = document.activeElement;
    await prepareModal();
    const uid = ++lightboxId;
    const dialog = document.createElement("dialog");
    dialog.className = "lightbox";
    dialog.setAttribute("aria-labelledby", `lightbox-title-${uid}`);
    dialog.innerHTML = `
      <div class="lightbox-shell">
        <div class="lightbox-head">
          <div class="lightbox-info">
            <h2 id="lightbox-title-${uid}">${escape(item.name)}</h2>
            <p class="muted" id="lightbox-size-${uid}">${item.scaled_to ? `${escape(t("app.reduced", { size: item.scaled_to.join(" × ") }))} · ` : ""}${escape(formatBytes(item.bytes))}</p>
          </div>
          <button type="button" class="secondary" data-lightbox="zoom" aria-pressed="false" aria-controls="lightbox-body-${uid}">${escape(t("chat.image_size"))}</button>
          <button type="button" class="icon-button" value="close" data-lightbox="close" aria-label="${escape(t("app.close"))}" title="${escape(t("app.close"))}">${icon("x")}</button>
        </div>
        <div class="lightbox-body" id="lightbox-body-${uid}" role="region" aria-labelledby="lightbox-title-${uid}">
          <img src="${url}" alt="${escape(item.name)}">
        </div>
      </div>`;
    dialog.setAttribute("aria-describedby", `lightbox-size-${uid}`);
    document.body.append(dialog);
    const zoom = required('[data-lightbox="zoom"]', dialog);
    const body = required(".lightbox-body", dialog);
    zoom.addEventListener("click", () => {
      const expanded = body.classList.toggle("actual-size");
      zoom.setAttribute("aria-pressed", String(expanded));
      body.tabIndex = expanded ? 0 : -1;
      if (expanded) {
        body.scrollLeft = (body.scrollWidth - body.clientWidth) / 2;
        body.scrollTop = (body.scrollHeight - body.clientHeight) / 2;
        body.focus();
      }
    });
    dialog.addEventListener("click", (event) => {
      if (event.target === dialog || (event.target as HTMLElement).closest('[data-lightbox="close"]')) {
        dialog.close();
      }
    });
    dialog.addEventListener("close", () => {
      URL.revokeObjectURL(url);
      dialog.remove();
      if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus();
    }, { once: true });
    dialog.showModal();
    required('[data-lightbox="close"]', dialog).focus();
  }

  async function importPastedImage(file?: File, quietIfEmpty = false) {
    if (appState.importingPaste) return;
    appState.importingPaste = true;
    ctx.renderComposer();
    try {
      let snapshot: Session | null = null;
      if (file) {
        if (file.size > 16 * 1024 * 1024) throw new Error(t("error.source_image_size"));
        const bytes = new Uint8Array(await file.arrayBuffer());
        if (bytes.byteLength > 0) {
          try {
            snapshot = await ipc.attachImage(bytes);
          } catch (error) {
            if (errorKey(error) !== "error.image_decode") throw error;
          }
        }
      }
      if (!snapshot) {
        snapshot = await ipc.clipboardImage();
      }
      setStatus();
      // Hide the clipboard offer until the clipboard changes again.
      appState.clipboard.usedChange = appState.clipboard.change;
      ctx.probeClipboardSoon(true);
      ctx.setSession(snapshot);
      if (!document.querySelector("dialog[open]")) ctx.dom.question.focus();
    } catch (error) {
      ctx.probeClipboardSoon();
      if (!quietIfEmpty || errorKey(error) !== "error.clipboard_image") {
        setStatus(errorText(error), true);
      }
    } finally {
      appState.importingPaste = false;
      ctx.renderComposer();
    }
  }

  /**
   * Whether the field takes the whole text in place of the selection. It cuts what it can't take, and
   * the WebKit of an early macOS 13 counts each line break as two characters.
   */
  function fitsInQuestion(text: string): boolean {
    const { value, selectionStart, selectionEnd, maxLength } = ctx.dom.question;
    const next = value.slice(0, selectionStart) + text + value.slice(selectionEnd);
    return next.replace(/\n/g, "\r\n").length <= maxLength;
  }

  async function attachPastedText(text: string) {
    if (appState.importingPaste) return;
    appState.importingPaste = true;
    ctx.renderComposer();
    await task(async () => {
      ctx.setSession(await ipc.attachText(text));
      setStatus(t("app.paste_attached", { count: formatCount(text.length) }));
    });
    appState.importingPaste = false;
    ctx.renderComposer();
  }

  function bind() {
    document.addEventListener("paste", (event) => {
      if (!event.isTrusted || document.querySelector("dialog[open]") || isOtherEditable(event.target)) return;
      appState.pasteEvents += 1;
      const clipboard = event.clipboardData;
      const file = Array.from(clipboard?.files ?? []).find(isImageFile)
        ?? Array.from(clipboard?.items ?? [])
          .map((item) => (item.kind === "file" ? item.getAsFile() : null))
          .find((candidate): candidate is File => Boolean(candidate && isImageFile(candidate)))
        ?? undefined;
      const types = Array.from(clipboard?.types ?? []);
      const hasImageType = types.some((kind) => kind.startsWith("image/"));
      const hasImageUri = types.includes("text/uri-list")
        && /\.(png|jpe?g|webp)(\r?\n|$)/i.test(clipboard?.getData("text/uri-list") ?? "");
      // Line breaks as the field will hold them.
      const text = (clipboard?.getData("text/plain") ?? "").replace(/\r\n?/g, "\n");
      if (!file && !hasImageType && !hasImageUri && text) {
        ctx.probeClipboardSoon();
        // Let native text paste run when focused in the composer, unless it would lose part of the text.
        if (event.target === ctx.dom.question && !fitsInQuestion(text)) {
          event.preventDefault();
          void attachPastedText(text);
        }
        return;
      }
      event.preventDefault();
      void importPastedImage(file, !file && !hasImageType && !hasImageUri && event.target !== ctx.dom.question);
    });
  }

  return {
    isOtherEditable,
    setDropActive,
    openAttachmentPreview,
    importPastedImage,
    bind,
  };
}
