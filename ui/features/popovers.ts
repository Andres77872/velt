import { ipc } from "../ipc/commands";
import { dictationModeIcon, dictationModeLabel, escape, icon, keycaps, required } from "../lib/dom";
import { t } from "../lib/i18n";
import type { TextKey } from "../lib/i18n";
import { announce, setStatus } from "../shell/status";
import { appState, currentProfile } from "../state/store";
import type { PopupKind } from "../state/store";
import type { DictationMode, Skill } from "../types";
import type { AppContext } from "./context";

type TriggeredPopup = Exclude<PopupKind, null | "command">;

const POPUP_ELEMENTS: Record<TriggeredPopup, { trigger: string; menu: string }> = {
  attach: { trigger: "#attach-button", menu: "#attach-menu" },
  skills: { trigger: "#skill-button", menu: "#skills-menu" },
  "dictation-mode": { trigger: "#dictation-mode-button", menu: "#dictation-mode-menu" },
};

/** One row of the `@` (add context) or `/` (skills and commands) listbox. */
interface CommandItem {
  group: TextKey;
  glyph: Parameters<typeof icon>[0];
  label: string;
  meta: string;
  mono: boolean;
  run: () => Promise<void> | void;
}

interface CommandMenu {
  kind: "mention" | "slash";
  /** Offset of the `@` or `/` that opened the menu. */
  start: number;
  items: CommandItem[];
  active: number;
}

export function createPopovers(ctx: AppContext) {
  let command: CommandMenu | null = null;

  function popupTrigger(which: TriggeredPopup) {
    return required(POPUP_ELEMENTS[which].trigger);
  }

  function popupMenu(which: Exclude<PopupKind, null>) {
    return required(which === "command" ? "#cmd-menu" : POPUP_ELEMENTS[which].menu);
  }

  function positionPopup() {
    const which = appState.popup;
    if (!which) return;
    const menu = popupMenu(which);
    // Footer menu: anchored to its own trigger.
    if (which === "dictation-mode") {
      const anchor = popupTrigger(which).getBoundingClientRect();
      const above = anchor.top - 14;
      const below = window.innerHeight - anchor.bottom - 14;
      const down = above < Math.min(menu.scrollHeight, 300) && below > above;
      menu.classList.toggle("below", down);
      menu.style.maxHeight = `${Math.max(1, Math.min(300, down ? below : above))}px`;
      const left = Math.max(8, Math.min(anchor.left, window.innerWidth - menu.offsetWidth - 8));
      menu.style.left = `${left - anchor.left}px`;
      return;
    }
    // Composer menus are siblings of the form inside .composer-slot.
    const slot = required("#composer-slot").getBoundingClientRect();
    const above = slot.top - 14;
    const below = window.innerHeight - slot.bottom - 14;
    const down = above < Math.min(menu.scrollHeight, 300) && below > above;
    menu.classList.toggle("below", down);
    menu.style.maxHeight = `${Math.max(1, Math.min(320, down ? below : above))}px`;
    const from = which === "command" ? slot.left + 8 : popupTrigger(which).getBoundingClientRect().left;
    const left = Math.max(0, Math.min(from - slot.left, slot.width - menu.offsetWidth));
    menu.style.left = `${Math.round(left)}px`;
  }

  function renderDictationModeOptions() {
    const current = appState.settings.audio.dictation_mode;
    const items: Array<{ id: DictationMode; titleKey: TextKey; descKey: TextKey }> = [
      { id: "toggle", titleKey: "voice.dictation_mode_toggle", descKey: "voice.dictation_mode_toggle_desc" },
      { id: "push_to_talk", titleKey: "voice.dictation_mode_ptt", descKey: "voice.dictation_mode_ptt_desc" },
      { id: "hybrid", titleKey: "voice.dictation_mode_hybrid", descKey: "voice.dictation_mode_hybrid_desc" },
      { id: "auto_stop", titleKey: "voice.dictation_mode_auto", descKey: "voice.dictation_mode_auto_desc" },
    ];
    required("#dictation-mode-menu").innerHTML = items.map((item) => {
      const selected = item.id === current;
      return `<button type="button" role="menuitemradio" aria-checked="${selected}" data-action="choose-dictation-mode" data-id="${item.id}" class="skill-option" aria-pressed="${selected}">
        <span class="skill-option-head"><span class="row">${icon(dictationModeIcon(item.id))}<strong>${escape(t(item.titleKey))}</strong></span>${selected ? icon("check") : ""}</span>
        <small>${escape(t(item.descKey))}</small>
      </button>`;
    }).join("");
    positionPopup();
  }

  function renderSkillOptions() {
    const filter = required<HTMLInputElement>("#filter-skills").value.trim().toLowerCase();
    const choices = appState.skills.filter((skill) =>
      skill.enabled && `${skill.name} ${skill.description}`.toLowerCase().includes(filter));
    const references = appState.chosenSkill?.references ?? [];
    required("#skill-options").innerHTML = choices.map((skill) => {
      const selected = skill.name === appState.chosenSkill?.name;
      return `<button type="button" data-action="choose-skill" data-id="${escape(skill.name)}" class="skill-option" aria-pressed="${selected}">
        <span class="skill-option-head"><strong>${escape(skill.name)}</strong>${selected ? icon("check") : ""}</span>
        <small>${escape(skill.description)}</small>
      </button>`;
    }).join("") + (references.length ? `
      <fieldset class="reference-list"><legend>${escape(t("app.include_refs"))}</legend>${references.map((name) =>
        `<label class="check"><input type="checkbox" data-reference="${escape(name)}" ${appState.referenceNames.includes(name) ? "checked" : ""}> ${escape(name)}</label>`).join("")}</fieldset>` : "")
      + (!choices.length ? `<button type="button" data-action="manage-skills">${escape(t("app.skill_library_open"))}</button>` : "");
    positionPopup();
  }

  function syncCommandAria() {
    const field = ctx.dom.question;
    const open = appState.popup === "command" && command;
    field.setAttribute("aria-expanded", String(Boolean(open)));
    if (open && command!.items.length) field.setAttribute("aria-activedescendant", `cmd-opt-${command!.active}`);
    else field.removeAttribute("aria-activedescendant");
  }

  function showPopup(which: PopupKind) {
    if (which && appState.launcher) {
      // Menus need room above the composer: grow the launcher into the panel first.
      void ctx.exitLauncher().then(() => {
        if (appState.popup === which) positionPopup();
      });
    }
    appState.popup = which;
    for (const [kind, selectors] of Object.entries(POPUP_ELEMENTS)) {
      const active = kind === which;
      required(selectors.menu).hidden = !active;
      required(selectors.trigger).setAttribute("aria-expanded", String(active));
    }
    required("#cmd-menu").hidden = which !== "command";
    if (which !== "command") command = null;
    syncCommandAria();
    if (which === "skills") renderSkillOptions();
    else if (which === "dictation-mode") renderDictationModeOptions();
    else positionPopup();
  }

  function useSkill(skill: Skill) {
    appState.chosenSkill = skill;
    appState.referenceNames = [];
    appState.recentSkill = skill.name;
    ctx.renderComposer();
    renderSkillOptions();
    if (appState.popup === "skills" && skill.references.length) {
      required<HTMLInputElement>("#skill-options [data-reference]").focus();
    } else {
      showPopup(null);
      ctx.dom.question.focus();
    }
  }

  async function selectDictationModeQuick(mode: DictationMode) {
    showPopup(null);
    if (appState.settings.audio.dictation_mode === mode) {
      ctx.dom.question.focus();
      return;
    }
    const nextAudio = { ...appState.settings.audio, dictation_mode: mode };
    const updated = await ipc.saveAudioSettings(nextAudio);
    ctx.setSettings(updated);
    const msg = t("voice.dictation_mode_saved", { mode: dictationModeLabel(mode) });
    setStatus(msg);
    announce(msg);
    ctx.dom.question.focus();
  }

  function closeWithFocus(): boolean {
    if (!appState.popup) return false;
    const which = appState.popup;
    showPopup(null);
    (which === "command" ? ctx.dom.question : popupTrigger(which)).focus();
    return true;
  }

  // ---- `@` and `/` listboxes, driven from the textarea with aria-activedescendant.

  /** The `@` or `/` token the caret is in, if any. `/` counts only at the very start of the field. */
  function tokenAtCaret(): { kind: CommandMenu["kind"]; start: number; query: string } | null {
    const field = ctx.dom.question;
    if (field.selectionStart !== field.selectionEnd) return null;
    const before = field.value.slice(0, field.selectionStart);
    const slash = /^\/(\S*)$/.exec(before);
    if (slash) return { kind: "slash", start: 0, query: slash[1].toLowerCase() };
    const mention = /(^|\s)@(\S*)$/.exec(before);
    if (mention) return { kind: "mention", start: before.length - mention[2].length - 1, query: mention[2].toLowerCase() };
    return null;
  }

  /** Removes the token that opened the menu (`@clip`, `/skill`) from the field. */
  function removeToken(menu: CommandMenu) {
    const field = ctx.dom.question;
    const end = field.selectionStart;
    const rest = field.value.slice(end);
    field.value = field.value.slice(0, menu.start) + (menu.kind === "slash" ? rest.replace(/^\s+/, "") : rest);
    field.setSelectionRange(menu.start, menu.start);
    ctx.sizeQuestion();
    ctx.saveDraftSoon();
    ctx.updateSend();
  }

  async function attachFrom(action: "attach-file" | "paste-image" | "paste-text") {
    const snapshot = action === "attach-file"
      ? await ipc.attachFile()
      : action === "paste-image" ? await ipc.clipboardImage() : await ipc.clipboardText();
    if (action !== "attach-file") appState.clipboard.usedChange = appState.clipboard.change;
    ctx.setSession(snapshot);
    ctx.dom.question.focus();
  }

  function skillItems(query: string, slash: boolean): CommandItem[] {
    return appState.skills
      .filter((skill) => skill.enabled && `${skill.name} ${skill.description}`.toLowerCase().includes(query))
      .map((skill) => ({
        group: slash ? "tab.skills" : "context.skill",
        glyph: "book-open",
        label: slash ? `/${skill.name}` : skill.name,
        meta: skill.description,
        mono: slash,
        run: () => useSkill(skill),
      }));
  }

  function commandItems(kind: CommandMenu["kind"], query: string): CommandItem[] {
    if (kind === "slash") {
      const canCall = Boolean(currentProfile()) && appState.settings.fish_audio_key_state !== "missing"
        && appState.voice.mode === "idle" && !appState.session.active_id;
      const commands: CommandItem[] = [
        { group: "command.commands", glyph: "plus", label: "/new", meta: t("command.new"), mono: true, run: () => ctx.newChat() },
      ];
      if (canCall) {
        commands.push({ group: "command.commands", glyph: "audio-lines", label: "/voice", meta: t("command.voice"), mono: true, run: () => ctx.startVoiceCallFlow() });
      }
      return [...skillItems(query, true), ...commands.filter((item) => item.label.slice(1).startsWith(query))];
    }
    const context: CommandItem[] = [];
    if (appState.clipboard.image) {
      context.push({ group: "context.title", glyph: "image", label: t("context.clipboard_image"), meta: "", mono: false, run: () => attachFrom("paste-image") });
    }
    if (appState.clipboard.text) {
      context.push({ group: "context.title", glyph: "clipboard", label: t("context.clipboard_text"), meta: "", mono: false, run: () => attachFrom("paste-text") });
    }
    context.push({ group: "context.title", glyph: "file-text", label: t("context.file"), meta: "", mono: false, run: () => attachFrom("attach-file") });
    return [...context.filter((item) => item.label.toLowerCase().includes(query)), ...skillItems(query, false)];
  }

  function renderCommandMenu() {
    if (!command) return;
    const box = required("#cmd-menu");
    box.setAttribute("aria-label", t(command.kind === "slash" ? "command.commands" : "context.title"));
    let group: TextKey | null = null;
    box.innerHTML = command.items.map((item, index) => {
      const heading = item.group !== group ? `<div class="cmd-group" role="presentation">${escape(t(item.group))}</div>` : "";
      group = item.group;
      return `${heading}<div class="cmd-item" role="option" id="cmd-opt-${index}" data-cmd="${index}" aria-selected="${index === command!.active}">
        ${icon(item.glyph)}<span class="cmd-name${item.mono ? " cmd-mono" : ""}">${escape(item.label)}</span>${item.meta ? `<span class="cmd-meta">${escape(item.meta)}</span>` : ""}</div>`;
    }).join("") + `<div class="cmd-foot" aria-hidden="true">${keycaps(["↑", "↓"])}<span>${escape(t("key.move"))}</span>${keycaps(["↵"])}<span>${escape(t(command.kind === "slash" ? "key.run" : "key.add"))}</span>${keycaps(["Esc"])}<span>${escape(t("key.close"))}</span></div>`;
    syncCommandAria();
    required(`#cmd-opt-${command.active}`, box).scrollIntoView({ block: "nearest" });
    positionPopup();
  }

  /** Called on every input in the composer: opens, filters or closes the `@` / `/` menu. */
  function syncCommandMenu() {
    const token = tokenAtCaret();
    if (!token || appState.session.active_id || appState.dictationSession) {
      if (appState.popup === "command") showPopup(null);
      return;
    }
    const items = commandItems(token.kind, token.query);
    if (!items.length) {
      // Nothing matches: close so Enter sends the text as typed (`/etc/hosts` is a question).
      if (appState.popup === "command") showPopup(null);
      return;
    }
    const sameMenu = command && command.kind === token.kind && command.start === token.start;
    command = { kind: token.kind, start: token.start, items, active: sameMenu ? Math.min(command!.active, items.length - 1) : 0 };
    if (appState.popup !== "command") showPopup("command");
    renderCommandMenu();
  }

  async function runCommand(index: number) {
    const menu = command;
    const item = menu?.items[index];
    if (!menu || !item) return;
    removeToken(menu);
    showPopup(null);
    ctx.dom.question.focus();
    await item.run();
  }

  /** Keyboard routing while a listbox is open; runs before Enter-to-send. Returns true when handled. */
  function handleCommandKeydown(event: KeyboardEvent): boolean {
    if (appState.popup !== "command" || !command || event.target !== ctx.dom.question) return false;
    if (event.altKey || event.ctrlKey || event.metaKey) return false;
    const count = command.items.length;
    const moves: Record<string, number> = {
      ArrowDown: (command.active + 1) % count,
      ArrowUp: (command.active - 1 + count) % count,
      Home: 0,
      End: count - 1,
    };
    if (Object.hasOwn(moves, event.key) && !event.shiftKey) {
      event.preventDefault();
      command.active = moves[event.key];
      renderCommandMenu();
      return true;
    }
    if ((event.key === "Enter" && !event.shiftKey) || event.key === "Tab") {
      event.preventDefault();
      if (event.key === "Tab" && command.kind === "slash" && command.items[command.active].mono) {
        // Tab completes the name; Enter runs it.
        const field = ctx.dom.question;
        const label = command.items[command.active].label;
        field.value = label + field.value.slice(field.selectionStart);
        field.setSelectionRange(label.length, label.length);
        ctx.sizeQuestion();
        syncCommandMenu();
        return true;
      }
      void runCommand(command.active).catch((error) => setStatus(String(error), true));
      return true;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      showPopup(null);
      return true;
    }
    return false;
  }

  function handlePopupKeydown(event: KeyboardEvent) {
    const which = appState.popup;
    if (!which || which === "command") return;
    if (!["ArrowDown", "ArrowUp", "Home", "End", "Enter"].includes(event.key)) return;
    const box = popupMenu(which);
    if (!(event.target instanceof HTMLElement) || !box.contains(event.target)) return;
    if (event.key === "Enter" && which === "skills" && event.target instanceof HTMLInputElement && event.target.type === "checkbox") {
      event.preventDefault();
      showPopup(null);
      ctx.dom.question.focus();
      return;
    }
    if (event.key === "Enter") return;
    const selector = which === "attach"
      ? '[role="menuitem"]'
      : which === "dictation-mode"
        ? '[role="menuitemradio"]'
        : 'button, input[data-reference]';
    const items = [...box.querySelectorAll<HTMLElement>(selector)];
    if (!items.length) return;
    if (event.key === "Home" || event.key === "End") {
      if (event.target.id === "filter-skills") return;
      event.preventDefault();
      (event.key === "Home" ? items[0] : items[items.length - 1])?.focus();
      return;
    }
    const current = items.findIndex((item) => item === event.target);
    if (current < 0 && event.target.id !== "filter-skills") return;
    event.preventDefault();
    if (which === "attach" || which === "dictation-mode") {
      const next = event.key === "ArrowDown"
        ? (current + 1) % items.length
        : (current - 1 + items.length) % items.length;
      items[next]?.focus();
    } else {
      const next = event.key === "ArrowDown" ? current + 1 : current < 0 ? items.length - 1 : current - 1;
      (items[next] ?? required("#filter-skills")).focus();
    }
  }

  function bind() {
    const field = ctx.dom.question;
    field.setAttribute("aria-haspopup", "listbox");
    field.setAttribute("aria-controls", "cmd-menu");
    field.setAttribute("aria-autocomplete", "list");
    field.setAttribute("aria-expanded", "false");
    required("#filter-skills").addEventListener("input", renderSkillOptions);
    field.addEventListener("input", syncCommandMenu);
    field.addEventListener("click", () => {
      if (appState.popup === "command" || field.value.includes("@") || field.value.startsWith("/")) syncCommandMenu();
    });
    const box = required("#cmd-menu");
    // Keep focus in the textarea while choosing with the pointer.
    box.addEventListener("pointerdown", (event) => event.preventDefault());
    box.addEventListener("click", (event) => {
      const row = (event.target as HTMLElement).closest<HTMLElement>("[data-cmd]");
      if (row) void runCommand(Number(row.dataset.cmd)).catch((error) => setStatus(String(error), true));
    });
    document.addEventListener("focusin", (event) => {
      const which = appState.popup;
      if (!which || !(event.target instanceof Element)) return;
      const menu = popupMenu(which);
      if (menu.contains(event.target)) return;
      if (which === "command") {
        if (event.target !== field) showPopup(null);
        return;
      }
      const trigger = popupTrigger(which);
      const anchor = which === "dictation-mode" ? trigger.parentElement : trigger;
      if (!anchor?.contains(event.target)) showPopup(null);
    });
  }

  return {
    showPopup,
    positionPopup,
    renderSkillOptions,
    renderDictationModeOptions,
    selectDictationModeQuick,
    useSkill,
    closeWithFocus,
    handlePopupKeydown,
    handleCommandKeydown,
    attachFrom,
    bind,
  };
}
