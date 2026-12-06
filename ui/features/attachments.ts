import { ipc } from "../ipc/commands";
import { errorKey, errorText, escape, formatBytes, icon, prepareModal, required } from "../lib/dom";
import { t } from "../lib/i18n";
import { setStatus } from "../shell/status";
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
          <h2 id="lightbox-title-${uid}">${escape(item.name)} <span class="muted">· ${escape(formatBytes(item.bytes))}</span></h2>
          <button type="button" class="icon-button" value="close" data-lightbox="close" aria-label="${escape(t("app.close"))}" title="${escape(t("app.close"))}">${icon("x")}</button>
        </div>
        <div class="lightbox-body">
          <img src="${url}" alt="${escape(item.name)}">
        </div>
      </div>`;
    document.body.append(dialog);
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
    if (appState.importingImage) return;
    appState.importingImage = true;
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
      ctx.setSession(snapshot);
      if (!document.querySelector("dialog[open]")) ctx.dom.question.focus();
    } catch (error) {
      if (!quietIfEmpty || errorKey(error) !== "error.clipboard_image") {
        setStatus(errorText(error), true);
      }
    } finally {
      appState.importingImage = false;
      ctx.renderComposer();
    }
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
      const hasPlainText = Boolean(clipboard?.getData("text/plain"));
      if (!file && !hasImageType && !hasImageUri && hasPlainText) {
        // Let native text paste run when focused in the composer.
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
