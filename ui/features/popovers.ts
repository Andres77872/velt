import { ipc } from "../ipc/commands";
import { dictationModeIcon, dictationModeLabel, escape, icon, required } from "../lib/dom";
import { t } from "../lib/i18n";
import type { TextKey } from "../lib/i18n";
import { announce, setStatus } from "../shell/status";
import { appState } from "../state/store";
import type { PopupKind } from "../state/store";
import type { DictationMode, Skill } from "../types";
import type { AppContext } from "./context";

const POPUP_ELEMENTS: Record<Exclude<PopupKind, null>, { trigger: string; menu: string }> = {
  attach: { trigger: "#attach-button", menu: "#attach-menu" },
  skills: { trigger: "#skill-button", menu: "#skills-menu" },
  "dictation-mode": { trigger: "#dictation-mode-button", menu: "#dictation-mode-menu" },
};

export function createPopovers(ctx: AppContext) {
  function popupTrigger(which: Exclude<PopupKind, null>) {
    return required(POPUP_ELEMENTS[which].trigger);
  }

  function popupMenu(which: Exclude<PopupKind, null>) {
    return required(POPUP_ELEMENTS[which].menu);
  }

  function positionPopup() {
    if (!appState.popup) return;
    const trigger = popupTrigger(appState.popup);
    const menu = popupMenu(appState.popup);
    const anchor = trigger.getBoundingClientRect();
    const above = anchor.top - 14;
    const below = window.innerHeight - anchor.bottom - 14;
    const down = above < Math.min(menu.scrollHeight, 300) && below > above;
    menu.classList.toggle("below", down);
    menu.style.maxHeight = `${Math.max(1, Math.min(300, down ? below : above))}px`;
    const left = Math.max(8, Math.min(anchor.left, window.innerWidth - menu.offsetWidth - 8));
    menu.style.left = `${left - anchor.left}px`;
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

  function showPopup(which: PopupKind) {
    appState.popup = which;
    for (const [kind, selectors] of Object.entries(POPUP_ELEMENTS)) {
      const active = kind === which;
      required(selectors.menu).hidden = !active;
      required(selectors.trigger).setAttribute("aria-expanded", String(active));
    }
    if (which === "skills") renderSkillOptions();
    else if (which === "dictation-mode") renderDictationModeOptions();
    else positionPopup();
  }

  function useSkill(skill: Skill) {
    appState.chosenSkill = skill;
    appState.referenceNames = [];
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
    const trigger = popupTrigger(appState.popup);
    showPopup(null);
    trigger.focus();
    return true;
  }

  function handlePopupKeydown(event: KeyboardEvent) {
    const which = appState.popup;
    if (!which) return;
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
    required("#filter-skills").addEventListener("input", renderSkillOptions);
    document.addEventListener("focusin", (event) => {
      if (!appState.popup || !(event.target instanceof Element)) return;
      const trigger = popupTrigger(appState.popup);
      if (!trigger.parentElement?.contains(event.target)) showPopup(null);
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
    bind,
  };
}
