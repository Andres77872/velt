import { chooseAction, displayShortcut, errorKey, errorText, required } from "../lib/dom";
import { t } from "../lib/i18n";
import type { Message } from "../lib/i18n";
import { appState } from "../state/store";
import { setStatus as panelStatus } from "../shell/status";
import type { Settings, Skill, UpdateSnapshot } from "../types";
import { hasEdits } from "./context";
import type { SettingsCallbacks, SettingsContext, SettingsTab } from "./context";
import { CommandsTab } from "./tabs/commands";
import { ConnectionsTab } from "./tabs/connections";
import { GeneralTab } from "./tabs/general";
import { SkillsTab } from "./tabs/skills";
import { ToolsTab } from "./tabs/tools";
import { VoiceTab } from "./tabs/voice";

export type { SettingsTab } from "./context";

// Only route errors that identify a specific field. Session and storage failures
// stay in the dialog's status area.
const errorFields: Record<string, string> = {
  "error.command_exists": "cmd_slug",
  "error.command_slug": "cmd_slug",
  "error.command_alias": "cmd_aliases",
  "error.command_aliases_limit": "cmd_aliases",
  "error.command_description": "cmd_description",
  "error.command_prompt": "cmd_prompt",
  "error.command_hint": "cmd_arg_hint",
  "error.skill_exists": "skill_name",
  "error.skill_name": "skill_name",
  "error.skill_description": "skill_description",
  "error.skill_body": "skill_body",
  "error.skill_header": "markdown",
  "error.key_header": "key_header",
  "error.api_base": "base_url",
  "error.api_base_parts": "base_url",
  "error.api_base_https": "base_url",
  "error.workspace": "workspace_id",
};

export class SettingsPanel {
  private tab: SettingsTab = "connections";
  private status = required<HTMLParagraphElement>("#settings-status");
  private content = required<HTMLDivElement>("#settings-content");
  private sectionPicker = required<HTMLSelectElement>("#section-picker");
  private compact = window.matchMedia("(max-width: 680px)");
  private renderGeneration = 0;
  private taskToken = 0;
  private activeTasks = new Map<string, number>();
  private returnFocus: HTMLElement | null = null;
  private confirming = false;

  private connectionsTab: ConnectionsTab;
  private commandsTab: CommandsTab;
  private skillsTab: SkillsTab;
  private toolsTab: ToolsTab;
  private voiceTab: VoiceTab;
  private generalTab: GeneralTab;

  constructor(
    private dialog: HTMLDialogElement,
    private callbacks: SettingsCallbacks,
  ) {
    const ctx: SettingsContext = {
      dialog: this.dialog,
      content: this.content,
      getTab: () => this.tab,
      getRenderGeneration: () => this.renderGeneration,
      hasActiveTask: (scope) => this.activeTasks.has(scope),
      confirmLeave: (form) => this.confirmLeave(form),
      setStatus: (text = "", isError = false) => this.setStatus(text, isError),
      runScoped: (scope, trigger, operation, keepFocus = false) =>
        this.runScoped(scope, trigger, operation, keepFocus),
      render: () => this.render(),
      close: () => this.close(),
      closeForSkill: (skill) => {
        this.returnFocus = null;
        this.dialog.close();
        this.callbacks.onSkill(skill);
      },
      closeForCommand: (command) => {
        this.returnFocus = null;
        this.dialog.close();
        this.callbacks.onCommand(command);
      },
      replaceSettings: (value) => {
        this.callbacks.onSettings(value);
        this.syncNavigation();
      },
      replaceSkills: (value) => this.callbacks.onSkills(value),
      replaceCommands: (value) => this.callbacks.onCommands(value),
      notifyUpdateState: (snapshot) => this.callbacks.onUpdateState(snapshot),
      requestRestart: (version) => this.callbacks.onRequestRestart(version),
      showUpdateGuide: () => this.callbacks.onShowUpdateGuide((msg) => {
        if (this.dialog.open) this.setStatus(msg);
      }),
    };

    this.connectionsTab = new ConnectionsTab(ctx);
    this.commandsTab = new CommandsTab(ctx);
    this.skillsTab = new SkillsTab(ctx);
    this.toolsTab = new ToolsTab(ctx);
    this.voiceTab = new VoiceTab(ctx);
    this.generalTab = new GeneralTab(ctx);

    this.compact.addEventListener("change", () => this.syncNavigation());
    // A wrapped label, a smaller window or a status message can cover the focused field.
    new ResizeObserver(() => {
      const focus = document.activeElement;
      if (focus instanceof HTMLElement && this.content.contains(focus)) {
        if (focus.hasAttribute("data-save-error")) {
          this.content.querySelector("#save-error")?.scrollIntoView({ block: "nearest" });
        }
        focus.scrollIntoView({ block: "nearest", inline: "nearest" });
      }
    }).observe(this.content);
    this.syncNavigation();
    dialog.addEventListener("click", (event) => {
      const button = (event.target as HTMLElement).closest<HTMLButtonElement>("button[data-settings]");
      if (button) void this.onButton(button);
    });
    dialog.addEventListener("submit", async (event) => {
      event.preventDefault();
      const form = event.target;
      if (!(form instanceof HTMLFormElement) || !this.validate(form)) return;
      if (!await this.onSubmit(form) || !form.dataset.returnToChat) return;
      if (form.dataset.returnToChat === "first") {
        this.returnFocus = null;
        const shortcut = appState.shortcut.effective;
        panelStatus(shortcut ? t("app.first_shortcut", { shortcut: displayShortcut(shortcut) }) : t("connection.save_done"));
      }
      this.dialog.close();
    });
    dialog.addEventListener("change", async (event) => {
      const input = event.target;
      if (input === this.sectionPicker) {
        const next = this.sectionPicker.value as SettingsTab;
        this.sectionPicker.value = this.tab;
        await this.switchTab(next);
        return;
      }
      if (this.generalTab.onChange(input)) return;
      this.voiceTab.onChange(input);
      this.connectionsTab.onChange(input);
      await this.toolsTab.onChange(input);
    });
    dialog.addEventListener("input", (event) => {
      const input = event.target as HTMLInputElement | HTMLTextAreaElement;
      if (input.name === "key") input.setCustomValidity("");
      if (input.hasAttribute("data-save-error")) this.clearFieldError();
      this.connectionsTab.onInput(input);
      this.commandsTab.onInput(input);
      this.skillsTab.onInput(input);
      this.voiceTab.onInput(input);
    });
    dialog.addEventListener("keydown", (event) => this.onKeydown(event));
    dialog.addEventListener("cancel", (event) => {
      if (this.generalTab.isRecordingShortcut()) {
        event.preventDefault();
        this.generalTab.stopRecordingShortcut(true);
        return;
      }
      if (this.tab === "commands" && this.commandsTab.isEditingCommand()) {
        event.preventDefault();
        void this.commandsTab.leaveEditor();
        return;
      }
      if (this.tab === "skills" && this.skillsTab.isEditingSkill()) {
        event.preventDefault();
        void this.skillsTab.leaveSkillEditor();
        return;
      }
      event.preventDefault();
      void this.close();
    });
    dialog.addEventListener("close", () => {
      if (this.dialog.open) return;
      this.generalTab.stopRecordingShortcut(false);
      this.voiceTab.onDialogClose();
      this.renderGeneration += 1;
      this.activeTasks.clear();
      this.connectionsTab.onDialogClose();
      this.content.replaceChildren();
      this.commandsTab.resetEditor(true);
      this.skillsTab.resetEditor(true);
      if (this.returnFocus?.dataset.action === "add-key" && !this.returnFocus.isConnected) {
        this.returnFocus = document.querySelector('.recovery-actions [data-action="retry"]');
      }
      if (this.returnFocus?.isConnected && this.returnFocus.getClientRects().length) this.returnFocus.focus();
      else required("#question").focus();
      this.returnFocus = null;
    });
  }

  isRecordingShortcut(): boolean {
    return this.generalTab.isRecordingShortcut();
  }

  async requestClose(): Promise<void> {
    await this.close();
  }

  syncShortcut() {
    this.generalTab.updateShortcutDisplay();
    if (this.dialog.open && this.tab === "voice") this.voiceTab.syncShortcutConflict();
  }

  syncReleaseState() {
    if (this.dialog.open && this.tab === "general") {
      this.generalTab.renderUpdatesSection();
    }
  }

  onMicTestEnded(error: Message | null) {
    this.voiceTab.onMicTestEnded(error);
  }

  showUpdates() {
    this.show("general");
    const section = this.content.querySelector<HTMLElement>("#updates-section");
    section?.scrollIntoView({ block: "nearest" });
    const target = section?.querySelector<HTMLElement>("button:not(:disabled), input:not(:disabled)");
    target?.focus();
  }

  show(tab: SettingsTab = "connections", profileId?: string, target?: "search" | "key" | "model") {
    if (!this.dialog.open) {
      const trigger = document.activeElement;
      this.returnFocus = trigger instanceof HTMLElement && trigger !== document.body ? trigger : null;
    }
    const preferred = profileId && appState.settings.profiles.some((p) => p.id === profileId)
      ? profileId
      : appState.settings.selected_profile || null;
    this.connectionsTab.setEditing(preferred);
    this.commandsTab.resetEditor(false);
    this.skillsTab.resetEditor(false);
    this.activateTab(tab);
    if (!this.dialog.open) {
      this.dialog.showModal();
      if (tab === "connections" && !appState.settings.profiles.length) {
        required('[name="provider"]', this.content).focus();
      } else this.focusSection();
    }
    if (tab === "voice" && appState.settings.fish_audio_key_state === "missing") this.voiceTab.focusKey();
    if (!target || !preferred || preferred !== profileId) return;
    if (target === "model") {
      const field = required<HTMLInputElement>('[name="model"]', this.content);
      field.focus();
      field.select();
    } else if (target === "key") {
      this.returnFocus = document.querySelector('.recovery-actions [data-action="add-key"]');
      this.connectionsTab.startKeySetup();
    } else if (tab === "tools") this.toolsTab.startSearchSetup(preferred);
    else this.connectionsTab.startSearchSetup();
  }

  /** A provider selector replaces just its own form. Leaving a tab covers all its forms. */
  private async confirmLeave(only?: HTMLFormElement): Promise<boolean> {
    if (this.activeTasks.has("submit") || this.confirming) return false;
    const forms = only ? [only] : [...this.content.querySelectorAll<HTMLFormElement>("form[data-form]")];
    const edited = forms.filter((form) => form.dataset.form === "skill" ? this.skillsTab.hasEdits() : hasEdits(form));
    if (!edited.length) return true;
    this.confirming = true;
    try {
      const multiple = edited.length > 1;
      const choice = await chooseAction(
        t("app.discard_title"), t(multiple ? "app.discard_detail_many" : "app.discard_detail"),
        t(multiple ? "app.save_all" : "app.save"),
        { cancel: t("app.keep_editing"), discard: t("app.discard_changes") },
      );
      if (!this.dialog.open || edited.some((form) => !form.isConnected)) return false;
      if (choice === "discard") return true;
      if (choice === "cancel") {
        if (document.activeElement?.matches("[data-tab], #section-picker")) this.focusSection();
        return false;
      }
      // Check every form before making any writes, then use the same saves as the explicit buttons.
      if (!edited.every((form) => this.validate(form))) return false;
      for (const form of edited) {
        if (!form.isConnected || !await this.onSubmit(form)) return false;
      }
      return true;
    } finally {
      this.confirming = false;
    }
  }

  private validate(form: HTMLFormElement): boolean {
    // Announce an empty credential as required on entry and invalid only after a save attempt.
    const key = form.querySelector<HTMLInputElement>('input[name="key"][aria-required="true"]:enabled');
    if (key && !key.value.trim()) {
      const section = key.closest("details");
      if (section) section.open = true;
      key.setCustomValidity(t("connection.key_missing"));
    }
    return form.reportValidity();
  }

  private clearFieldError() {
    const field = this.content.querySelector<HTMLElement>("[data-save-error]");
    if (!field) return;
    field.removeAttribute("aria-invalid");
    if (field.dataset.saveError) field.setAttribute("aria-describedby", field.dataset.saveError);
    else field.removeAttribute("aria-describedby");
    delete field.dataset.saveError;
    this.content.querySelector("#save-error")?.remove();
  }

  private showFieldError(error: unknown): boolean {
    const key = errorKey(error);
    if (!Object.hasOwn(errorFields, key)) return false;
    const field = this.content.querySelector<HTMLElement>(`[name="${errorFields[key]}"]:enabled`)
      ?? (key.startsWith("error.skill_") ? this.content.querySelector<HTMLElement>('[name="markdown"]') : null);
    if (!field || field.closest("[hidden]")) return false;
    const section = field.closest("details");
    if (section) section.open = true;
    this.clearFieldError();
    const detail = document.createElement("p");
    detail.className = "field-error error";
    detail.id = "save-error";
    detail.textContent = errorText(error);
    // Keep the error outside the label so the accessible name does not change.
    const label = field.closest("label") ?? field;
    (label.parentElement?.matches(".field-pair") ? label.parentElement : label).after(detail);
    field.dataset.saveError = field.getAttribute("aria-describedby") ?? "";
    field.setAttribute("aria-describedby", `${field.dataset.saveError} save-error`.trim());
    field.setAttribute("aria-invalid", "true");
    field.focus();
    detail.scrollIntoView({ block: "nearest" });
    field.scrollIntoView({ block: "nearest" });
    return true;
  }

  private activateTab(tab: SettingsTab) {
    this.generalTab.stopRecordingShortcut(false);
    this.tab = tab;
    this.setStatus();
    this.render();
    this.content.scrollTop = 0;
    this.focusSection();
  }

  private async switchTab(tab: SettingsTab) {
    if (this.tab === tab) return;
    this.generalTab.stopRecordingShortcut(false);
    if (!await this.confirmLeave()) return;
    this.commandsTab.resetEditor(false);
    this.skillsTab.resetEditor(false);
    this.activateTab(tab);
  }

  private async close() {
    this.generalTab.stopRecordingShortcut(false);
    if (!await this.confirmLeave()) return;
    this.dialog.close();
  }

  private setStatus(text = "", isError = false) {
    this.status.textContent = text;
    this.status.classList.toggle("error", isError);
    this.status.setAttribute("role", isError ? "alert" : "status");
  }

  private async runScoped(
    scope: string,
    trigger: HTMLElement | null,
    operation: (isCurrent: () => boolean) => Promise<void>,
    keepFocus = false,
  ) {
    if (this.activeTasks.has(scope)) return;
    const token = ++this.taskToken;
    const gen = this.renderGeneration;
    this.activeTasks.set(scope, token);
    this.setStatus();
    if (trigger) {
      trigger.setAttribute("aria-busy", "true");
      if (keepFocus) trigger.setAttribute("aria-disabled", "true");
      else if (trigger instanceof HTMLButtonElement) trigger.disabled = true;
    }
    const isCurrent = () => this.dialog.open
      && this.renderGeneration === gen
      && this.activeTasks.get(scope) === token;
    try {
      await operation(isCurrent);
    } catch (error) {
      if (isCurrent() && !(scope === "submit" && this.showFieldError(error))) this.setStatus(errorText(error), true);
    } finally {
      if (this.activeTasks.get(scope) === token) this.activeTasks.delete(scope);
      if (trigger?.isConnected) {
        trigger.removeAttribute("aria-busy");
        if (keepFocus) trigger.removeAttribute("aria-disabled");
        else if (trigger instanceof HTMLButtonElement) trigger.disabled = false;
      }
    }
  }

  private focusSection() {
    const control = this.sectionPicker.parentElement?.hidden ? required(`#tab-${this.tab}`, this.dialog) : this.sectionPicker;
    control.focus();
  }

  private syncNavigation() {
    const compact = this.compact.matches || appState.settings.text_size !== "standard";
    const restore = document.activeElement?.matches("[data-tab], #section-picker");
    required(".tabs", this.dialog).hidden = compact;
    required(".section-picker", this.dialog).hidden = !compact;
    this.sectionPicker.value = this.tab;
    for (const button of this.dialog.querySelectorAll<HTMLButtonElement>("[data-tab]")) {
      const active = button.dataset.tab === this.tab;
      button.setAttribute("aria-selected", String(active));
      button.tabIndex = active ? 0 : -1;
    }
    this.content.setAttribute("role", compact ? "region" : "tabpanel");
    this.content.setAttribute("aria-labelledby", `tab-${this.tab}`);
    if (restore) this.focusSection();
  }

  private render() {
    this.renderGeneration += 1;
    this.generalTab.stopRecordingShortcut(false);
    this.voiceTab.stopMicTest();
    this.syncNavigation();
    this.content.classList.toggle("connection-content", this.tab === "connections");
    if (this.tab === "connections") this.connectionsTab.render();
    if (this.tab === "commands") this.commandsTab.render();
    if (this.tab === "skills") this.skillsTab.render();
    if (this.tab === "tools") this.toolsTab.render(appState.settings.selected_profile);
    if (this.tab === "voice") this.voiceTab.render();
    if (this.tab === "general") this.generalTab.render();
  }

  private onKeydown(event: KeyboardEvent) {
    const target = event.target;
    if (event.isComposing || !(target instanceof HTMLElement)) return;
    if (this.generalTab.onKeydown(event)) return;
    if (target.matches("[data-tab]")) {
      const tabs = [...this.dialog.querySelectorAll<HTMLButtonElement>("[data-tab]")];
      const index = tabs.findIndex((tab) => tab === target);
      const positions: Record<string, number> = {
        ArrowLeft: (index - 1 + tabs.length) % tabs.length,
        ArrowRight: (index + 1) % tabs.length,
        Home: 0,
        End: tabs.length - 1,
      };
      if (Object.hasOwn(positions, event.key)) {
        event.preventDefault();
        void this.switchTab(tabs[positions[event.key]].dataset.tab as SettingsTab);
      }
      return;
    }
    this.connectionsTab.onKeydown(event, target);
  }

  private async onButton(button: HTMLButtonElement) {
    const action = button.dataset.settings ?? "";
    const id = button.dataset.id ?? "";
    if (action === "close") { await this.close(); return; }
    if (action === "tab") {
      await this.switchTab(button.dataset.tab as SettingsTab);
      return;
    }
    if (await this.connectionsTab.onButton(action, id, button)) return;
    if (await this.commandsTab.onButton(action, id, button)) return;
    if (await this.skillsTab.onButton(action, id, button)) return;
    if (await this.toolsTab.onButton(action, id, button)) return;
    if (await this.voiceTab.onButton(action, id, button)) return;
    await this.generalTab.onButton(action, id, button);
  }

  private async onSubmit(form: HTMLFormElement): Promise<boolean> {
    const data = new FormData(form);
    const submitButton = form.querySelector<HTMLButtonElement>('[type="submit"]');
    const formType = form.dataset.form ?? "form";
    let saved = false;
    await this.runScoped("submit", submitButton, async (isCurrent) => {
      if (formType === "profile") {
        saved = await this.connectionsTab.onSubmit(form, data, isCurrent);
        return;
      }
      if (formType === "command") await this.commandsTab.onSubmit(data, isCurrent);
      else if (formType === "tools") await this.toolsTab.onSubmitTools(form, data, isCurrent);
      else if (formType === "search-key") await this.toolsTab.onSubmitSearchKey(form, data, isCurrent);
      else if (formType === "skill") await this.skillsTab.onSubmit(isCurrent);
      else if (formType === "fish-key") await this.voiceTab.onSubmitFishKey(data, isCurrent);
      else if (formType === "voice") await this.voiceTab.onSubmitVoice(data, isCurrent);
      else if (formType === "shortcut") await this.generalTab.onSubmitShortcut(form, data, isCurrent);
      else return;
      saved = true;
    });
    return saved && this.dialog.open;
  }
}

export type { Settings, Skill, UpdateSnapshot };
