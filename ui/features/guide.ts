import {
  dictationShortcutConflict, displayDictationShortcut, displayShortcut, escape, icon, prepareModal,
  primaryShortcut, required, safeIcon,
} from "../lib/dom";
import { messageText, t } from "../lib/i18n";
import type { TextKey } from "../lib/i18n";
import { appState } from "../state/store";
import type { PromptCommand } from "../types";

const actions: Record<string, TextKey> = {
  toes: "app.action.toes", toen: "app.action.toen", explain: "app.action.explain", rewrite: "app.action.rewrite",
  extend: "app.action.extend", fix: "app.action.fix", shorten: "app.action.shorten", define: "app.action.define",
};

export function commandLabel(command: PromptCommand) {
  return command.origin === "builtin" && !command.modified && Object.hasOwn(actions, command.id)
    ? t(actions[command.id]) : command.description || `#${command.slug}`;
}

function shortcuts() {
  const { shortcut, settings } = appState;
  const dictation = settings.audio.dictation_shortcut;
  const conflict = dictationShortcutConflict(dictation, shortcut);
  const shift = t("key.shift");
  const rows: [TextKey, string][] = [
    ["help.open", shortcut.effective ? displayShortcut(shortcut.effective) : t("help.no_binding")],
    ["general.call_shortcut", shortcut.call.effective ? displayShortcut(shortcut.call.effective) : messageText(shortcut.call.detail)],
    ["help.title", "F1"],
    ["app.settings", primaryShortcut(",")],
    ["app.open_full_app", primaryShortcut("J")],
    ["help.hide", "Esc"],
    ["app.new_chat", primaryShortcut("N")],
    ["app.send", t("help.enter")],
    ["help.new_line", `${shift}+${t("help.enter")}`],
    ["app.choose_file", primaryShortcut("O")],
    ["app.open_commands", "#"],
    ["help.context", "@"],
    ["app.open_skills", "/"],
    ["help.options", "Alt+↓"],
    ["app.stop", primaryShortcut(".")],
    ["help.read", "F6"],
    ["help.copy", primaryShortcut(`${shift}+C`)],
    ["help.zoom_in", primaryShortcut("+")],
    ["help.zoom_out", primaryShortcut("−")],
    ["help.zoom_reset", primaryShortcut("0")],
    ["voice.dictate", conflict ? t("voice.dictation_shortcut_conflict", { shortcut: displayShortcut(conflict) })
      : displayDictationShortcut(dictation)],
    ["help.call", primaryShortcut(`${shift}+L`)],
    ["voice.call_transcript", primaryShortcut("J")],
    ["help.mute", primaryShortcut(`${shift}+M`)],
    ["voice.dictate_cancel", "Esc"],
  ];
  return rows.map(([key, keys]) =>
    `<li><span>${escape(t(key))}</span><kbd>${escape(keys)}</kbd></li>`).join("");
}

function quickActions() {
  const { clipboard, commands, recentSkill, skills } = appState;
  const skill = skills.find((entry) => entry.enabled && entry.name === recentSkill);
  const button = (action: string, id: string, glyph: string, label: string, detail = "") =>
    `<li><button type="button" data-action="${action}" data-id="${escape(id)}">${icon(safeIcon(glyph))}
      <span>${escape(label)}</span>${detail ? `<code>${escape(detail)}</code>` : ""}</button></li>`;
  return [
    clipboard.image ? button("suggest-screenshot", "", "image", t("app.suggest_screenshot")) : "",
    clipboard.text ? button("suggest-clipboard", "", "clipboard", t("app.suggest_clipboard")) : "",
    skill ? button("choose-skill", skill.name, "book-open", skill.name) : "",
    ...commands.filter((cmd) => cmd.enabled).map((cmd) =>
      button("use-command", cmd.id, cmd.icon, commandLabel(cmd), `#${cmd.slug}`)),
    button("attach-file", "", "paperclip", t("app.choose_file")),
  ].join("");
}

function normalize(value: string) {
  return value.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").replace(/\s+/g, "");
}

export async function showGuide(mode: "shortcuts" | "actions") {
  await prepareModal();
  if (document.querySelector(".guide[open]")) return;
  const keyboard = mode === "shortcuts";
  const dialog = document.createElement("dialog");
  dialog.className = "guide";
  dialog.setAttribute("aria-labelledby", "guide-title");
  const filter = t(keyboard ? "help.filter" : "help.actions");
  dialog.innerHTML = `
    <div class="settings-head">
      <h2 id="guide-title">${escape(t(keyboard ? "help.title" : "cmd.more_actions"))}</h2>
      <button class="icon-button" aria-label="${escape(t("app.close"))}">${icon("x")}</button>
    </div>
    <input type="text" role="searchbox" autofocus aria-label="${escape(filter)}" placeholder="${escape(filter)}">
    <p class="muted" role="status" aria-atomic="true"></p>
    <ul tabindex="${keyboard ? 0 : -1}" aria-labelledby="guide-title">${keyboard ? shortcuts() : quickActions()}</ul>`;
  const search = required<HTMLInputElement>("input", dialog);
  const list = required("ul", dialog);
  const status = required("p", dialog);
  const entries = [...list.querySelectorAll("li")];
  function applyFilter() {
    const words = search.value.trim().split(/[\s+]+/).map(normalize);
    let count = 0;
    for (const entry of entries) {
      const text = normalize(entry.textContent ?? "");
      entry.hidden = !words.every((word) => text.includes(word));
      if (!entry.hidden) count += 1;
    }
    list.scrollTop = 0;
    status.textContent = !search.value && !keyboard ? t("help.action_guide")
      : t(!count ? "help.empty" : count === 1 ? "help.one" : "help.count", { count });
  }
  applyFilter();
  search.addEventListener("input", applyFilter);
  dialog.addEventListener("keydown", (event) => {
    if (event.isComposing || event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    dialog.close();
  });
  search.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowDown" && event.key !== "Enter") return;
    event.preventDefault();
    (list.querySelector<HTMLElement>("li:not([hidden]) button") ?? list).focus();
  });
  dialog.addEventListener("click", (event) => {
    if ((event.target as Element).closest("button")) dialog.close();
  });
  dialog.addEventListener("close", () => dialog.remove(), { once: true });
  required("#app").append(dialog);
  dialog.showModal();
}
