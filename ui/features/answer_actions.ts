import { ipc } from "../ipc/commands";
import { confirmAction, escape, prepareModal, required } from "../lib/dom";
import { t } from "../lib/i18n";
import { setStatus } from "../shell/status";
import { appState } from "../state/store";
import type { Turn } from "../types";
import type { AppContext } from "./context";
import { destination } from "./navigation";

export async function editQuestion(ctx: AppContext, turn: Turn) {
  const field = ctx.dom.question;
  const prefix = field.value ? `${field.value}\n` : "";
  if (prefix.length + turn.question.length > field.maxLength) {
    setStatus(t("chat.no_room"), true);
    return;
  }
  if ((prefix || appState.session.attachments.length || appState.chosenSkill)
    && !await confirmAction(t("chat.add_title"), t("chat.add_detail"), t("chat.append"))) return;
  ctx.leaveReading();
  ctx.showPopup(null);
  field.value = prefix + turn.question;
  ctx.sizeQuestion();
  ctx.renderComposer();
  ctx.saveDraftSoon();
  field.focus();
  field.setSelectionRange(prefix.length, field.value.length);
  setStatus(t(turn.attachments.length || turn.skill || turn.command ? "chat.text_only" : "chat.draft_done"));
}

export async function regenerate(ctx: AppContext, turn: Turn) {
  if (appState.pending || appState.session.active_id) return;
  const target = appState.settings.profiles.find((item) => item.id === turn.profile_id);
  if (!target) {
    setStatus(t("error.connection_existing"), true);
    return;
  }
  const detail = [
    t("chat.target", { target: destination(target) }),
    t("chat.regenerate_detail"),
    turn.attachments.length && t("chat.files", { files: turn.attachments.join(", ") }),
    turn.skill && t("chat.skill", { skill: turn.skill }),
    turn.command && t("chat.regenerate_command", { slug: turn.command.slug }),
    turn.search_service && t("chat.regenerate_search", { service: turn.search_service }),
  ].filter(Boolean).join("\n");
  if (!await confirmAction(t("chat.regenerate_title"), detail, t("chat.regenerate"))) return;
  ctx.leaveReading();
  appState.pending = true;
  ctx.renderComposer();
  try {
    ctx.setSession(await ipc.regenerate(turn.id));
    ctx.dom.question.focus();
  } finally {
    appState.pending = false;
    ctx.renderComposer();
  }
}

export async function exportExchange(turn: Turn) {
  const markdown = await ipc.previewExchange(turn.id);
  await prepareModal();
  const dialog = document.createElement("dialog");
  dialog.className = "export-preview";
  dialog.setAttribute("aria-labelledby", "export-title");
  dialog.setAttribute("aria-describedby", "export-help");
  dialog.innerHTML = `
    <form method="dialog" class="stack">
      <header>
        <h2 id="export-title">${escape(t("chat.export"))}</h2>
        <p class="muted" id="export-help">${escape(t("chat.export_guide"))}</p>
      </header>
      <textarea readonly aria-label="Markdown" spellcheck="false" rows="10"></textarea>
      <div class="form-actions">
        <button class="quiet" value="cancel" autofocus>${escape(t("app.cancel"))}</button>
        <button class="primary" value="save">${escape(t("chat.export_button"))}</button>
      </div>
    </form>`;
  // The provider's Markdown is always text in this preview, never executable HTML.
  required<HTMLTextAreaElement>("textarea", dialog).value = markdown;
  document.body.append(dialog);
  const selected = new Promise<boolean>((resolve) => {
    dialog.addEventListener("close", () => {
      dialog.remove();
      resolve(dialog.returnValue === "save");
    }, { once: true });
  });
  dialog.showModal();
  if (await selected && await ipc.exportExchange(turn.id)) setStatus(t("chat.exported"));
}
