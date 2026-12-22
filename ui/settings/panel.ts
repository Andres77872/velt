import { errorText, required } from "../lib/dom";
import type { Message } from "../lib/i18n";
import { appState } from "../state/store";
import type { Settings, Skill, UpdateSnapshot } from "../types";
import { discardEdits, hasEdits } from "./context";
import type { SettingsCallbacks, SettingsContext, SettingsTab } from "./context";
import { CommandsTab } from "./tabs/commands";
import { ConnectionsTab } from "./tabs/connections";
import { GeneralTab } from "./tabs/general";
import { SkillsTab } from "./tabs/skills";
import { ToolsTab } from "./tabs/tools";
import { VoiceTab } from "./tabs/voice";

export type { SettingsTab } from "./context";

export class SettingsPanel {
  private tab: SettingsTab = "connections";
  private status = required<HTMLParagraphElement>("#settings-status");
  private content = required<HTMLDivElement>("#settings-content");
  private renderGeneration = 0;
  private taskToken = 0;
  private activeTasks = new Map<string, number>();
  private returnFocus: HTMLElement | null = null;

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
      hasCurrentEdits: () => this.hasCurrentEdits(),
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
      replaceSettings: (value) => this.callbacks.onSettings(value),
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

    dialog.addEventListener("click", (event) => {
      const button = (event.target as HTMLElement).closest<HTMLButtonElement>("button[data-settings]");
      if (button) void this.onButton(button);
    });
    dialog.addEventListener("submit", (event) => {
      event.preventDefault();
      const form = event.target;
      if (form instanceof HTMLFormElement) void this.onSubmit(form);
    });
    dialog.addEventListener("change", async (event) => {
      const input = event.target;
      if (this.generalTab.onChange(input)) return;
      this.voiceTab.onChange(input);
      this.connectionsTab.onChange(input);
      await this.toolsTab.onChange(input);
    });
    dialog.addEventListener("input", (event) => {
      const input = event.target as HTMLInputElement | HTMLTextAreaElement;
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
      if (this.hasCurrentEdits()) {
        event.preventDefault();
        void this.close();
      }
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
      if (this.returnFocus?.isConnected && this.returnFocus.getClientRects().length) this.returnFocus.focus();
      else required("#question").focus();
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

  show(tab: SettingsTab = "connections", profileId?: string, forSearch = false) {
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
      required(`#tab-${tab}`, this.dialog).focus();
    }
    if (!forSearch || !preferred) return;
    if (tab === "tools") this.toolsTab.startSearchSetup(preferred);
    else this.connectionsTab.startSearchSetup();
  }

  private hasCurrentEdits(): boolean {
    if (this.tab === "skills" && this.skillsTab.isEditingSkill()) {
      return this.skillsTab.hasEdits();
    }
    return hasEdits(this.content);
  }

  private activateTab(tab: SettingsTab) {
    this.generalTab.stopRecordingShortcut(false);
    this.tab = tab;
    this.setStatus();
    this.render();
    required(`#tab-${tab}`, this.dialog).focus();
  }

  private async switchTab(tab: SettingsTab) {
    if (this.tab === tab) return;
    this.generalTab.stopRecordingShortcut(false);
    if (this.hasCurrentEdits() && !await discardEdits()) {
      required(`#tab-${this.tab}`, this.dialog).focus();
      return;
    }
    this.commandsTab.resetEditor(false);
    this.skillsTab.resetEditor(false);
    this.activateTab(tab);
  }

  private async close() {
    this.generalTab.stopRecordingShortcut(false);
    if (this.hasCurrentEdits() && !await discardEdits()) return;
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
      if (isCurrent()) this.setStatus(errorText(error), true);
    } finally {
      if (this.activeTasks.get(scope) === token) this.activeTasks.delete(scope);
      if (trigger?.isConnected) {
        trigger.removeAttribute("aria-busy");
        if (keepFocus) trigger.removeAttribute("aria-disabled");
        else if (trigger instanceof HTMLButtonElement) trigger.disabled = false;
      }
    }
  }

  private render() {
    this.renderGeneration += 1;
    this.generalTab.stopRecordingShortcut(false);
    this.voiceTab.stopMicTest();
    for (const button of this.dialog.querySelectorAll<HTMLButtonElement>("[data-tab]")) {
      const active = button.dataset.tab === this.tab;
      button.setAttribute("aria-selected", String(active));
      button.tabIndex = active ? 0 : -1;
    }
    this.content.setAttribute("aria-labelledby", `tab-${this.tab}`);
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

  private async onSubmit(form: HTMLFormElement) {
    const data = new FormData(form);
    const submitButton = form.querySelector<HTMLButtonElement>('[type="submit"]');
    const formType = form.dataset.form ?? "form";
    await this.runScoped(`submit:${formType}`, submitButton, async (isCurrent) => {
      if (formType === "profile") await this.connectionsTab.onSubmit(form, data, isCurrent);
      else if (formType === "command") await this.commandsTab.onSubmit(data, isCurrent);
      else if (formType === "tools") await this.toolsTab.onSubmitTools(form, data, isCurrent);
      else if (formType === "search-key") await this.toolsTab.onSubmitSearchKey(form, data, isCurrent);
      else if (formType === "skill") await this.skillsTab.onSubmit(isCurrent);
      else if (formType === "fish-key") await this.voiceTab.onSubmitFishKey(data, isCurrent);
      else if (formType === "voice") await this.voiceTab.onSubmitVoice(data, isCurrent);
      else if (formType === "shortcut") await this.generalTab.onSubmitShortcut(form, data, isCurrent);
    });
  }
}

export type { Settings, Skill, UpdateSnapshot };
