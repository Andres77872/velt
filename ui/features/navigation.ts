import { ipc } from "../ipc/commands";
import { detectActiveCommand } from "../lib/command_matcher";
import { chooseAction, confirmAction } from "../lib/dom";
import { t } from "../lib/i18n";
import { providerName } from "../settings/context";
import { setStatus } from "../shell/status";
import { appState, currentProfile } from "../state/store";
import { needsKey } from "../types";
import type { ChatChange, Profile } from "../types";
import type { AppContext } from "./context";

export function destination(profile: Profile) {
  const service = profile.provider === "compatible" ? profile.base_url : providerName(profile.provider);
  return [...new Set([profile.name, service, profile.model])].join(" · ");
}

export function createNavigation(ctx: AppContext) {
  const field = ctx.dom.question;
  function editor() {
    return {
      start: field.selectionStart, end: field.selectionEnd, direction: field.selectionDirection,
      top: field.scrollTop, feedTop: ctx.dom.feed.scrollTop,
      skill: appState.chosenSkill?.name, references: [...appState.referenceNames],
    };
  }
  // The backend owns chat content. Keep only presentation state and the skill selection here.
  let previous: ReturnType<typeof editor> | undefined;

  function hasWork() {
    const { session } = appState;
    return Boolean(session.turns.length || field.value || session.attachments.length || appState.chosenSkill);
  }

  function busy() {
    return appState.pending || appState.importingPaste || appState.dictationSession
      || appState.voice.mode === "call" || appState.voice.mode === "dictation";
  }

  async function apply(change: ChatChange | { kind: "clear" }) {
    if (busy()) return;
    ctx.showPopup(null);
    ctx.leaveReading();
    ctx.clearDraftTimer();
    const before = editor();
    const session = appState.session;
    appState.pending = true;
    field.readOnly = true;
    ctx.renderComposer();
    try {
      if (session.active_id && change.kind === "new") ctx.setSession(await ipc.stop());
      const next = change.kind === "clear" ? await ipc.newChat() : await ipc.changeChat(change, field.value);
      const restoring = change.kind === "restore";
      const selected = change.kind === "switch" ? change.profile_id
        : restoring ? session.previous_chat?.profile_id : null;
      if (selected) appState.settings = { ...appState.settings, selected_profile: selected };
      const cursor = restoring ? previous : change.kind === "switch" || change.kind === "forget" ? before : undefined;
      if (!next.previous_chat) previous = undefined;
      else if (change.kind !== "switch" || session.turns.length) previous = before;
      const skill = cursor?.skill ? appState.skills.find((s) => s.name === cursor.skill && s.enabled) : undefined;
      appState.chosenSkill = skill;
      appState.referenceNames = skill && cursor ? cursor.references.filter((name) => skill.references.includes(name)) : [];
      ctx.setSession(next, true);
      if (cursor) {
        field.setSelectionRange(cursor.start, cursor.end, cursor.direction);
        field.scrollTop = cursor.top;
        if (restoring || change.kind === "forget") ctx.dom.feed.scrollTop = cursor.feedTop;
      }
      if (restoring && ((cursor?.skill && !skill) || appState.referenceNames.length !== (cursor?.references.length ?? 0))) {
        setStatus(t("chat.restore_skill"), true);
      } else if (restoring) setStatus(t("chat.return_done"));
      else if (change.kind === "switch") {
        const profile = currentProfile();
        if (profile) setStatus(t("chat.changed", { name: destination(profile) }));
      } else if (change.kind === "forget") setStatus(t("chat.forgot"));
      else if (change.kind === "new") setStatus(t("chat.previous_saved"));
      field.focus({ preventScroll: true });
    } finally {
      field.readOnly = false;
      appState.pending = false;
      ctx.renderComposer();
      if (field.value !== appState.session.draft) ctx.saveDraftSoon();
    }
  }

  async function switchProfile(id: string) {
    const { session, settings, chosenSkill } = appState;
    const profile = settings.profiles.find((p) => p.id === id);
    // Keep the native select on the committed choice while the decision is pending.
    ctx.renderComposer();
    if (!profile || id === settings.selected_profile || session.active_id || busy()) return;
    if (hasWork()) {
      const command = detectActiveCommand(field.value, appState.commands)?.command;
      const effective = settings.profiles.find((p) => p.id === command?.profile_id) ?? profile;
      const details = [
        t("chat.target", { target: destination(profile) }),
        session.turns.length && t("chat.fresh"),
        session.turns.length && session.previous_chat && t("chat.replace"),
        (field.value || session.attachments.length || chosenSkill) && t("chat.review_draft"),
        session.attachments.length && t("chat.files", { files: session.attachments.map((f) => f.name).join(", ") }),
        chosenSkill && t("chat.skill", { skill: chosenSkill.name }),
        command && effective !== profile && t("chat.override", { command: command.slug, target: destination(effective) }),
        needsKey(effective) && t("chat.no_key"),
        !effective.capabilities.vision && session.attachments.some((f) => f.kind === "image") && t("chat.needs_vision"),
      ].filter(Boolean).join("\n");
      if (!await confirmAction(t("chat.change_title"), details, t("chat.primary"))) return;
    }
    await apply({ kind: "switch", profile_id: id });
  }

  async function newChat() {
    if (busy() || !hasWork()) return;
    const detail = [t("chat.start_detail"), appState.session.previous_chat && t("chat.replace")].filter(Boolean).join("\n");
    const result = await chooseAction(t("app.new_chat_title"), detail, t("app.new_chat"), { discard: t(appState.session.previous_chat ? "chat.clear" : "chat.clear_single") });
    if (result !== "cancel") await apply(result === "discard" ? { kind: "clear" } : { kind: "new" });
  }

  async function restoreChat() {
    const past = appState.session.previous_chat;
    if (!past || appState.session.active_id || busy()) return;
    const model = await ipc.previousChatMismatch();
    const target = appState.settings.profiles.find((p) => p.id === past.profile_id);
    if (model && !target) {
      if (await confirmAction(t("chat.unknown"), t("chat.removed", { model }), t("chat.forget"), true)) {
        await apply({ kind: "forget" });
      }
      return;
    }
    if (model && target) {
      const result = await chooseAction(t("chat.route_changed"), t("chat.route_detail", { model }),
        t("app.edit_connection"), { discard: t("chat.forget") });
      if (result === "confirm") ctx.showSettings("connections", target.id, model !== target.model ? "model" : undefined);
      else if (result === "discard") await apply({ kind: "forget" });
      return;
    }
    const keep = hasWork();
    const detail = [
      past.profile_id && (target ? destination(target) : t("chat.unknown")),
      t("chat.saved_turns", { count: past.turn_count }),
      t(keep ? "chat.return_detail" : "chat.restore_only"),
    ].filter(Boolean).join("\n");
    const result = await chooseAction(t("chat.return_title"), detail, t("chat.return"), { discard: t("chat.forget") });
    if (result === "confirm") await apply({ kind: "restore", keep_current: keep });
    else if (result === "discard") await apply({ kind: "forget" });
  }

  return { newChat, restoreChat, switchProfile };
}
