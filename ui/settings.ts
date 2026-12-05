import { Channel, invoke } from "@tauri-apps/api/core";
import { AudioVisualizer } from "./audio_viz";
import {
  captureShortcut, confirmAction, dictationModeIcon, displayDictationShortcut, displayShortcut,
  errorText, escape, formatBytes, icon, isMac, required,
} from "./dom";
import { messageText, t } from "./i18n";
import type { Language, Message, TextKey } from "./i18n";
import { searchProviders, searchRoute, supportsHostedSearch } from "./types";
import type {
  AudioDevices, AudioSettings, Auth, AvailableUpdate, CatalogModel, Dialect, DictationMode,
  DictationShortcut, FishLatency, FishTtsModel, FishVoiceSummary, InstallKind, KeyState,
  Profile, Provider, SearchProvider, Settings, Shortcut, Skill, UpdateSnapshot, VoiceCatalogPage,
  VoiceInputMode,
} from "./types";

export type SettingsTab = "connections" | "skills" | "tools" | "voice" | "general";
type SkillFile = Skill & { markdown: string };
type SkillEditorMode = "structured" | "raw";

interface ParsedSkill {
  name: string;
  description: string;
  extraLines: string[];
  body: string;
}

const providers = ["open_ai", "anthropic", "open_router", "compatible"] as const;
const providerNames = {
  open_ai: "OpenAI", anthropic: "Anthropic", open_router: "OpenRouter",
};
function providerName(provider: Provider) {
  return provider === "compatible" ? t("connection.compatible") : providerNames[provider];
}
function searchOptions(selected?: SearchProvider | null) {
  return Object.entries(searchProviders).map(([id, name]) =>
    `<option value="${id}" ${id === selected ? "selected" : ""}>${name}</option>`).join("");
}
const catalogFields = new Set(["provider", "auth", "base_url", "key_header", "workspace_id", "key", "clear_key"]);
const keyNames: Record<KeyState, TextKey> = {
  saved: "connection.key_saved",
  session: "connection.key_session",
  missing: "connection.key_missing",
};
const installKindKeys: Record<InstallKind, TextKey> = {
  linux_app_image: "update.install_appimage",
  linux_deb: "update.install_deb",
  linux_quick_install: "update.install_quick",
  linux_portable: "update.install_portable",
  mac_os_app: "update.install_macos",
  development: "update.install_dev",
  other: "update.install_other",
};
const MAX_VISIBLE_MODELS = 50;

function hasEdits(root: ParentNode) {
  return [...root.querySelectorAll<HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>(
    "input[name]:not(:disabled), select[name]:not(:disabled), textarea[name]:not(:disabled)",
  )].some((field) => {
    if (field.closest("[hidden]")) return false;
    if (field instanceof HTMLSelectElement) {
      const initial = [...field.options].find((option) => option.defaultSelected) ?? field.options[0];
      return field.value !== initial?.value;
    }
    if (field instanceof HTMLInputElement && (field.type === "checkbox" || field.type === "radio")) {
      return field.checked !== field.defaultChecked;
    }
    return field.value !== field.defaultValue;
  });
}

function discardEdits() {
  return confirmAction(t("app.discard_title"), t("app.discard_detail"), t("app.discard_changes"));
}

function unquoteYamlScalar(raw: string): string | null {
  const value = raw.trim();
  if (!value) return "";
  if (value === "|" || value === ">" || value.startsWith("|-") || value.startsWith(">-") || value.startsWith("|+") || value.startsWith(">+")) {
    return null;
  }
  if (value.startsWith('"') && value.endsWith('"') && value.length >= 2) {
    try {
      const parsed: unknown = JSON.parse(value);
      return typeof parsed === "string" ? parsed : null;
    } catch {
      return null;
    }
  }
  if (value.startsWith("'") && value.endsWith("'") && value.length >= 2) {
    return value.slice(1, -1).replace(/''/g, "'");
  }
  return value;
}

function formatYamlScalar(value: string): string {
  const trimmed = value.replace(/\r\n?/g, "\n");
  const needsQuotes = trimmed !== trimmed.trim()
    || /[\n\t:#[\]{},&*!|>'"%@`?]/.test(trimmed)
    || /^(?:true|false|null|~|yes|no|on|off|-?\d+(?:\.\d+)?)$/i.test(trimmed)
    || trimmed.startsWith("-");
  return needsQuotes ? JSON.stringify(trimmed) : trimmed;
}

function parseSkillMarkdown(markdown: string): ParsedSkill | null {
  const normalized = markdown.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
  if (!normalized.startsWith("---\n")) return null;
  const lines = normalized.split("\n");
  let closing = -1;
  for (let i = 1; i < lines.length; i += 1) {
    if (lines[i].trimEnd() === "---") {
      closing = i;
      break;
    }
  }
  if (closing < 0) return null;
  const frontmatter = lines.slice(1, closing);
  let name: string | null = null;
  let description: string | null = null;
  const extraLines: string[] = [];
  for (const line of frontmatter) {
    if (!line.trim()) continue;
    if (/^\s/.test(line)) return null;
    const match = line.match(/^([A-Za-z0-9_-]+):(.*)$/);
    if (!match) return null;
    const [, key, rest] = match;
    if (key === "name") {
      if (name !== null) return null;
      const parsed = unquoteYamlScalar(rest);
      if (parsed === null) return null;
      name = parsed;
    } else if (key === "description") {
      if (description !== null) return null;
      const parsed = unquoteYamlScalar(rest);
      if (parsed === null) return null;
      description = parsed;
    } else {
      extraLines.push(line);
    }
  }
  if (name === null || description === null) return null;
  const body = lines.slice(closing + 1).join("\n").replace(/^\n+/, "");
  return { name, description, extraLines, body };
}

function composeSkillMarkdown(parsed: ParsedSkill): string {
  const header = [
    "---",
    `name: ${formatYamlScalar(parsed.name.trim())}`,
    `description: ${formatYamlScalar(parsed.description.trim())}`,
    ...parsed.extraLines,
    "---",
  ];
  const body = parsed.body.replace(/\r\n?/g, "\n").replace(/^\n+/, "");
  return `${header.join("\n")}\n\n${body.endsWith("\n") || !body ? body : `${body}\n`}`;
}

export class SettingsPanel {
  private tab: SettingsTab = "connections";
  private editing: string | null = null;
  private skillFile: { markdown: string; name: string; revision: string | null } | null = null;
  private skillOriginalMarkdown = "";
  private skillMode: SkillEditorMode = "structured";
  private skillExtraLines: string[] = [];
  private skillRawFallbackNotice = false;
  private skillFilter = "";
  private status = required<HTMLParagraphElement>("#settings-status");
  private content = required<HTMLDivElement>("#settings-content");
  private shortcut: Shortcut;
  private updateSnapshot: UpdateSnapshot;
  private renderGeneration = 0;
  private taskToken = 0;
  private activeTasks = new Map<string, number>();
  private models: CatalogModel[] = [];
  private catalogRequest = 0;
  private returnFocus: HTMLElement | null = null;
  private recordingShortcut = false;
  private audioDevices: AudioDevices | null = null;
  private micTestActive = false;
  private micTestGen = 0;
  private micVisualizer: AudioVisualizer | null = null;
  private voiceCatalogOpen = false;
  private voiceCatalogScope: "licensed" | "community" | "mine" = "licensed";
  private voiceCatalogQuery = "";
  private voiceCatalogPage = 1;
  private voiceCatalogHasMore = false;
  private voiceCatalogItems: FishVoiceSummary[] = [];
  private voiceCatalogRequest = 0;

  constructor(
    private dialog: HTMLDialogElement,
    private settings: Settings,
    private skills: Skill[],
    shortcut: Shortcut,
    updateSnapshot: UpdateSnapshot,
    private onSettings: (value: Settings) => void,
    private onSkills: (value: Skill[]) => void,
    private onSkill: (skill: Skill) => void,
    private onUpdateState: (snapshot: UpdateSnapshot) => void,
    private renderNotes: (markdown: string) => string,
    private onRequestRestart: (version: string) => Promise<void>,
  ) {
    this.shortcut = shortcut;
    this.updateSnapshot = updateSnapshot;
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
      if (input instanceof HTMLInputElement && input.name === "web_search") this.updateSearchRouteDetails();
      if (input instanceof HTMLInputElement && input.name === "dictation_mode") this.syncVoiceModelFields();
      if (input instanceof HTMLInputElement && input.id === "auto-update-check") {
        void this.changeAutoUpdate(input);
        return;
      }
      if (!(input instanceof HTMLSelectElement)) return;
      if (input.name === "provider" || input.name === "auth") this.connectionFields();
      if (input.name === "tts_model") this.syncVoiceModelFields();
      if (input.id === "tools-profile") {
        const next = input.value;
        const toolsForm = this.content.querySelector<HTMLElement>("#tools-profile-section");
        if (toolsForm && hasEdits(toolsForm)) {
          input.value = [...input.options].find((option) => option.defaultSelected)?.value ?? "";
          if (!await discardEdits()) return;
        }
        this.renderToolsProfile(next);
        required("#tools-profile", this.content).focus();
      }
      if (input.id === "search-key-provider") {
        const next = input.value as SearchProvider;
        const form = required<HTMLFormElement>('[data-form="search-key"]', this.content);
        if (hasEdits(form)) {
          input.value = form.dataset.provider!;
          if (!await discardEdits()) return;
          input.value = next;
        }
        this.renderSearchKey(next);
      }
      if (input.name === "search_provider") {
        const route = this.updateSearchRouteDetails();
        const searchKeyForm = this.content.querySelector<HTMLFormElement>('[data-form="search-key"]');
        if (searchKeyForm && !hasEdits(searchKeyForm)) {
          const explicit = input.value as SearchProvider | "";
          const target = explicit || (route && (route.state === "key" || route.state === "ready") ? "brave" : null);
          if (target) {
            required<HTMLSelectElement>("#search-key-provider", this.content).value = target;
            this.renderSearchKey(target);
          }
        }
      }
      if (input.id === "interface-language") void this.changeLanguage(input);
    });
    dialog.addEventListener("input", (event) => {
      const input = event.target as HTMLInputElement | HTMLTextAreaElement;
      if (input.form?.dataset.form === "profile" && catalogFields.has(input.name)) this.resetModels();
      if (input.id === "model-filter") this.renderModelMatches(input.value);
      if (input.id === "settings-skill-filter") {
        this.skillFilter = input.value;
        this.renderSkillLibraryItems();
      }
      if (input.name === "skill_description") {
        const counter = this.content.querySelector("#skill-desc-count");
        if (counter) counter.textContent = `${input.value.length} / 1,024`;
      }
      if (input.name === "tts_speed") {
        const label = this.content.querySelector("#voice-speed-label");
        if (label) label.textContent = t("voice.speed", { value: Number(input.value).toFixed(2) });
      }
      if (input.name === "drama_temperature") {
        const label = this.content.querySelector("#voice-temp-label");
        if (label) label.textContent = t("voice.drama_temp", { value: Number(input.value).toFixed(2) });
      }
      if (input.name === "drama_top_p") {
        const label = this.content.querySelector("#voice-topp-label");
        if (label) label.textContent = t("voice.drama_top_p", { value: Number(input.value).toFixed(2) });
      }
      if (input.id === "voice-catalog-filter") {
        this.voiceCatalogQuery = input.value;
        void this.loadVoiceCatalog(1, false);
      }
    });
    dialog.addEventListener("keydown", (event) => this.onKeydown(event));
    dialog.addEventListener("cancel", (event) => {
      if (this.recordingShortcut) {
        event.preventDefault();
        this.stopRecordingShortcut(true);
        return;
      }
      if (this.tab === "skills" && this.skillFile !== null) {
        event.preventDefault();
        void this.leaveSkillEditor();
        return;
      }
      if (this.hasCurrentEdits()) {
        event.preventDefault();
        void this.close();
      }
    });
    dialog.addEventListener("close", () => {
      if (this.dialog.open) return;
      this.stopRecordingShortcut(false);
      this.stopMicTest();
      this.voiceCatalogOpen = false;
      this.voiceCatalogRequest += 1;
      this.renderGeneration += 1;
      this.activeTasks.clear();
      this.catalogRequest += 1;
      this.content.replaceChildren();
      this.skillFile = null;
      this.skillFilter = "";
      if (this.returnFocus?.isConnected && this.returnFocus.getClientRects().length) this.returnFocus.focus();
      else required("#question").focus();
    });
  }

  isRecordingShortcut(): boolean {
    return this.recordingShortcut;
  }

  async requestClose(): Promise<void> {
    await this.close();
  }

  private hasCurrentEdits(): boolean {
    if (this.tab === "skills" && this.skillFile !== null) {
      return this.currentSkillMarkdown() !== this.skillOriginalMarkdown;
    }
    return hasEdits(this.content);
  }

  private currentSkillMarkdown(): string {
    if (!this.skillFile) return "";
    if (this.skillMode === "raw") {
      return this.content.querySelector<HTMLTextAreaElement>('[name="markdown"]')?.value ?? this.skillFile.markdown;
    }
    const name = this.content.querySelector<HTMLInputElement>('[name="skill_name"]')?.value ?? this.skillFile.name;
    const description = this.content.querySelector<HTMLInputElement>('[name="skill_description"]')?.value ?? "";
    const body = this.content.querySelector<HTMLTextAreaElement>('[name="skill_body"]')?.value ?? "";
    return composeSkillMarkdown({
      name,
      description,
      extraLines: this.skillExtraLines,
      body,
    });
  }

  private openSkillEditor(entry: { markdown: string; name: string; revision: string | null }) {
    this.skillFile = { ...entry };
    this.skillOriginalMarkdown = entry.markdown;
    const parsed = parseSkillMarkdown(entry.markdown);
    if (parsed) {
      this.skillMode = "structured";
      this.skillExtraLines = parsed.extraLines;
      this.skillRawFallbackNotice = false;
      this.skillOriginalMarkdown = composeSkillMarkdown(parsed);
      this.skillFile.markdown = this.skillOriginalMarkdown;
    } else {
      this.skillMode = "raw";
      this.skillExtraLines = [];
      this.skillRawFallbackNotice = true;
    }
    this.setStatus();
    this.render();
    const focusTarget = this.skillMode === "raw"
      ? '[name="markdown"]'
      : entry.revision ? '[name="skill_description"]' : '[name="skill_name"]';
    required(focusTarget, this.content).focus();
  }

  private async leaveSkillEditor() {
    if (this.hasCurrentEdits() && !await discardEdits()) return;
    const previousName = this.skillFile?.name ?? "";
    this.skillFile = null;
    this.skillRawFallbackNotice = false;
    this.setStatus();
    this.render();
    const backFocus = previousName
      ? this.content.querySelector<HTMLElement>(`[data-settings="edit-skill"][data-id="${CSS.escape(previousName)}"]`)
      : null;
    (backFocus ?? required('[data-settings="new-skill"]', this.content)).focus();
  }

  private stopRecordingShortcut(restoreFocus: boolean) {
    if (!this.recordingShortcut) return;
    this.recordingShortcut = false;
    const button = this.content.querySelector<HTMLButtonElement>('[data-settings="record-shortcut"]');
    if (button) {
      button.setAttribute("aria-pressed", "false");
      button.innerHTML = `${icon("keyboard")}<span>${escape(t("general.shortcut_record"))}</span>`;
      if (restoreFocus) button.focus();
    }
  }

  private onKeydown(event: KeyboardEvent) {
    const target = event.target;
    if (event.isComposing || !(target instanceof HTMLElement)) return;
    if (this.recordingShortcut) {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape" && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey) {
        this.stopRecordingShortcut(true);
        this.setStatus();
        return;
      }
      const captured = captureShortcut(event);
      if (captured.modifiersOnly) return;
      if (captured.needsModifier) {
        this.setStatus(t("general.shortcut_need_modifier"), true);
        return;
      }
      if (captured.chord) {
        const input = this.content.querySelector<HTMLInputElement>('[name="shortcut"]');
        if (input) input.value = captured.chord;
        this.stopRecordingShortcut(false);
        this.setStatus();
        this.content.querySelector<HTMLButtonElement>('[data-form="shortcut"] [type="submit"]')?.focus();
      }
      return;
    }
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
    const catalog = this.content.querySelector("#model-catalog:not([hidden])");
    if (event.key === "Escape" && catalog && (catalog.contains(target) || target.matches('[data-settings="load-models"]'))) {
      event.preventDefault();
      this.resetModels();
      required('[data-settings="load-models"]', this.content).focus();
      return;
    }
    if (!catalog?.contains(target)) return;
    const filter = required("#model-filter", catalog);
    const options = [...catalog.querySelectorAll<HTMLButtonElement>("#model-results button")];
    if (event.key === "Enter" && target === filter) {
      event.preventDefault();
      if (options.length === 1) options[0].click();
      else options[0]?.focus();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const index = options.findIndex((item) => item === target);
      const offset = event.key === "ArrowDown" ? 1 : -1;
      (options[index < 0 && offset < 0 ? options.length - 1 : index + offset] ?? filter).focus();
    }
  }

  update(settings: Settings, skills: Skill[], shortcut: Shortcut) {
    this.settings = settings;
    this.skills = skills;
    this.updateShortcut(shortcut);
  }

  updateShortcut(shortcut: Shortcut) {
    this.shortcut = shortcut;
    if (this.dialog.open && this.tab === "general") {
      const status = this.content.querySelector("#current-shortcut");
      if (status) status.textContent = this.shortcutText();
    }
  }

  updateReleaseState(snapshot: UpdateSnapshot) {
    this.updateSnapshot = snapshot;
    if (this.dialog.open && this.tab === "general") {
      this.renderUpdatesSection();
    }
  }

  showUpdates() {
    this.show("general");
    const section = this.content.querySelector<HTMLElement>("#updates-section");
    section?.scrollIntoView({ block: "nearest" });
    const target = section?.querySelector<HTMLElement>("button:not(:disabled), input:not(:disabled)");
    target?.focus();
  }

  show(tab: SettingsTab = "connections", profileId?: string) {
    if (!this.dialog.open) {
      const trigger = document.activeElement;
      this.returnFocus = trigger instanceof HTMLElement && trigger !== document.body ? trigger : null;
    }
    const preferred = profileId && this.settings.profiles.some((p) => p.id === profileId)
      ? profileId
      : this.settings.selected_profile || null;
    this.editing = preferred;
    this.skillFile = null;
    this.skillRawFallbackNotice = false;
    this.activateTab(tab);
    if (!this.dialog.open) {
      this.dialog.showModal();
      required(`#tab-${tab}`, this.dialog).focus();
    }
  }

  private activateTab(tab: SettingsTab) {
    this.stopRecordingShortcut(false);
    this.tab = tab;
    this.setStatus();
    this.render();
    required(`#tab-${tab}`, this.dialog).focus();
  }

  private async switchTab(tab: SettingsTab) {
    if (this.tab === tab) return;
    this.stopRecordingShortcut(false);
    if (this.hasCurrentEdits() && !await discardEdits()) {
      required(`#tab-${this.tab}`, this.dialog).focus();
      return;
    }
    this.skillFile = null;
    this.activateTab(tab);
  }

  private async close() {
    this.stopRecordingShortcut(false);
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

  private replaceSettings(value: Settings) {
    this.settings = value;
    this.onSettings(value);
  }

  private replaceSkills(value: Skill[]) {
    this.skills = value;
    this.onSkills(value);
  }

  private render() {
    this.renderGeneration += 1;
    this.stopRecordingShortcut(false);
    this.stopMicTest();
    for (const button of this.dialog.querySelectorAll<HTMLButtonElement>("[data-tab]")) {
      const active = button.dataset.tab === this.tab;
      button.setAttribute("aria-selected", String(active));
      button.tabIndex = active ? 0 : -1;
    }
    this.content.setAttribute("aria-labelledby", `tab-${this.tab}`);
    this.content.classList.toggle("connection-content", this.tab === "connections");
    if (this.tab === "connections") this.renderConnections();
    if (this.tab === "skills") this.renderSkills();
    if (this.tab === "tools") this.renderTools(this.settings.selected_profile);
    if (this.tab === "voice") this.renderVoice();
    if (this.tab === "general") this.renderGeneral();
  }

  onMicTestEnded(error: Message | null) {
    this.micTestGen += 1;
    this.stopMicTest(false);
    if (error) this.setStatus(messageText(error), true);
  }

  private stopMicTest(notifyBackend = true) {
    this.micTestGen += 1;
    const wasStarting = this.activeTasks.has("mic-test");
    if (!this.micTestActive) {
      if (notifyBackend && wasStarting) {
        void invoke("stop_mic_test").catch(() => {});
      }
      return;
    }
    this.micTestActive = false;
    this.micVisualizer?.stop();
    this.micVisualizer = null;
    if (notifyBackend) {
      void invoke("stop_mic_test").catch(() => {});
    }
    const btn = this.content.querySelector<HTMLButtonElement>('[data-settings="toggle-mic-test"]');
    if (btn) {
      btn.setAttribute("aria-pressed", "false");
      btn.innerHTML = `${icon("mic")}<span>${escape(t("voice.mic_test"))}</span>`;
    }
  }

  private renderVoice() {
    const a = this.settings.audio;
    const keyState = this.settings.fish_audio_key_state;
    const checked = (value: boolean) => (value ? " checked" : "");
    const inputOpts = this.audioDeviceOptions("input", a.input_device ?? "");
    const outputOpts = this.audioDeviceOptions("output", a.output_device ?? "");
    const permWarn = this.audioDevices?.permission_denied
      ? `<p class="muted error" role="alert">${escape(t("error.mic_permission"))}</p>`
      : "";

    const dictationModes: Array<{
      id: DictationMode;
      titleKey: TextKey;
      descKey: TextKey;
      badgeKey?: TextKey;
    }> = [
      { id: "toggle", titleKey: "voice.dictation_mode_toggle", descKey: "voice.dictation_mode_toggle_desc" },
      { id: "push_to_talk", titleKey: "voice.dictation_mode_ptt", descKey: "voice.dictation_mode_ptt_desc" },
      { id: "hybrid", titleKey: "voice.dictation_mode_hybrid", descKey: "voice.dictation_mode_hybrid_desc", badgeKey: "voice.hybrid_badge" },
      { id: "auto_stop", titleKey: "voice.dictation_mode_auto", descKey: "voice.dictation_mode_auto_desc" },
    ];
    const modeCardsHtml = dictationModes.map((mode) => `
      <label class="mode-card">
        <input type="radio" name="dictation_mode" value="${mode.id}"${checked(a.dictation_mode === mode.id)}>
        <span class="mode-card-body">
          <span class="mode-card-head">
            <span class="mode-card-title">${icon(dictationModeIcon(mode.id))}<strong>${escape(t(mode.titleKey))}</strong></span>
            ${mode.badgeKey ? `<span class="badge">${escape(t(mode.badgeKey))}</span>` : ""}
          </span>
          <small class="muted">${escape(t(mode.descKey))}</small>
        </span>
      </label>`).join("");

    const silencePresets = [
      { ms: 1200, label: t("voice.dictation_silence_fast") },
      { ms: 1800, label: t("voice.dictation_silence_balanced") },
      { ms: 2600, label: t("voice.dictation_silence_relaxed") },
    ];
    const hasSilencePreset = silencePresets.some((p) => p.ms === a.dictation_silence_ms);
    const silenceOptionsHtml = [
      ...silencePresets.map((p) =>
        `<option value="${p.ms}"${a.dictation_silence_ms === p.ms ? " selected" : ""}>${escape(p.label)}</option>`),
      ...(!hasSilencePreset
        ? [`<option value="${a.dictation_silence_ms}" selected>${(a.dictation_silence_ms / 1000).toFixed(1)} s</option>`]
        : []),
    ].join("");

    this.content.innerHTML = `
      <div class="stack voice-settings">
        <form data-form="fish-key" class="stack compact">
          <h2>${escape(t("voice.fish_key_title"))}</h2>
          <p class="muted">${escape(t("voice.fish_key_help"))}</p>
          <label>${escape(t("voice.fish_key"))}
            <input name="key" type="password" autocomplete="new-password" spellcheck="false" placeholder="${escape(t(keyNames[keyState]))}">
          </label>
          <label class="check"><input name="session_only" type="checkbox"${checked(keyState === "session")}> ${escape(t("tools.session_only"))}</label>
          <div class="form-actions">
            <button class="primary" type="submit">${escape(t("voice.save_key"))}</button>
            <button class="secondary" type="button" data-settings="test-fish-key">${escape(t("voice.test_key"))}</button>
            ${keyState !== "missing" ? `<button class="quiet danger" type="button" data-settings="clear-fish-key">${escape(t("voice.remove_key"))}</button>` : ""}
          </div>
        </form>

        <form data-form="voice" class="stack general-section">
          <h2>${escape(t("voice.dictation_section"))}</h2>
          <fieldset class="mode-cards-group">
            <legend>${escape(t("voice.dictation_mode"))}</legend>
            <div class="mode-cards">${modeCardsHtml}</div>
          </fieldset>

          <div class="field-pair">
            <label>${escape(t("voice.dictation_shortcut"))}
              <select name="dictation_shortcut">
                <option value="primary_shift_v"${a.dictation_shortcut === "primary_shift_v" ? " selected" : ""}>${escape(t("voice.shortcut_primary_shift_v", { combo: displayDictationShortcut("primary_shift_v") }))}</option>
                <option value="ctrl_space"${a.dictation_shortcut === "ctrl_space" ? " selected" : ""}>${escape(t("voice.shortcut_ctrl_space"))}</option>
                <option value="right_ctrl"${a.dictation_shortcut === "right_ctrl" ? " selected" : ""}>${escape(t("voice.shortcut_right_ctrl"))}</option>
                <option value="alt_space"${a.dictation_shortcut === "alt_space" ? " selected" : ""}>${escape(t("voice.shortcut_alt_space", { combo: displayDictationShortcut("alt_space") }))}</option>
                <option value="f8"${a.dictation_shortcut === "f8" ? " selected" : ""}>${escape(t("voice.shortcut_f8"))}</option>
              </select>
            </label>
            <label>${escape(t("voice.language"))}
              <select name="stt_language">
                <option value=""${!a.stt_language ? " selected" : ""}>${escape(t("voice.language_auto"))}</option>
                <option value="en"${a.stt_language === "en" ? " selected" : ""}>${escape(t("language.english"))}</option>
                <option value="es"${a.stt_language === "es" ? " selected" : ""}>${escape(t("language.spanish"))}</option>
              </select>
            </label>
          </div>
          <p class="muted">${escape(t("voice.dictation_shortcut_help"))}</p>

          <label data-auto-stop-only>${escape(t("voice.dictation_silence"))}
            <select name="dictation_silence_ms">${silenceOptionsHtml}</select>
          </label>

          <div class="stack compact">
            <label class="check"><input type="checkbox" name="auto_send_dictation"${checked(a.auto_send_dictation)}> ${escape(t("voice.auto_send"))}</label>
            <label class="check"><input type="checkbox" name="dictation_sounds"${checked(a.dictation_sounds)}> ${escape(t("voice.dictation_sounds"))}</label>
          </div>

          <h2 class="general-section">${escape(t("voice.behavior_section"))}</h2>
          <fieldset class="mode-cards-group">
            <legend>${escape(t("voice.voice_call_mode"))}</legend>
            <div class="mode-cards compact">
              <label class="mode-card compact">
                <input type="radio" name="voice_input_mode" value="hands_free"${checked(a.voice_input_mode === "hands_free")}>
                <span class="mode-card-body">
                  <span class="mode-card-title">${icon("audio-lines")}<strong>${escape(t("voice.handsfree"))}</strong></span>
                  <small class="muted">${escape(t("voice.handsfree_hint"))}</small>
                </span>
              </label>
              <label class="mode-card compact">
                <input type="radio" name="voice_input_mode" value="push_to_talk"${checked(a.voice_input_mode === "push_to_talk")}>
                <span class="mode-card-body">
                  <span class="mode-card-title">${icon("hand")}<strong>${escape(t("voice.ptt"))}</strong></span>
                  <small class="muted">${escape(t("voice.ptt_hint"))}</small>
                </span>
              </label>
            </div>
          </fieldset>
          <div class="stack compact">
            <label class="check"><input type="checkbox" name="echo_cancellation"${checked(a.echo_cancellation)}> ${escape(t("voice.echo_cancel"))}</label>
            <label class="check"><input type="checkbox" name="barge_in"${checked(a.barge_in)}> ${escape(t("voice.barge_in"))}</label>
            <label class="check"><input type="checkbox" name="expressive_cues"${checked(a.expressive_cues)}> ${escape(t("voice.expressive_cues"))}</label>
            <label class="check"><input type="checkbox" name="stop_mic_on_hide"${checked(a.stop_mic_on_hide)}> ${escape(t("voice.stop_on_hide"))}</label>
          </div>

          <h2 class="general-section">${escape(t("voice.output_section"))}</h2>
          <div class="field-pair">
            <label>${escape(t("voice.model"))}
              <select name="tts_model">
                <option value="s3-pro"${a.tts_model === "s3-pro" ? " selected" : ""}>${escape(t("voice.model_s3_pro"))}</option>
                <option value="drama-3"${a.tts_model === "drama-3" ? " selected" : ""}>${escape(t("voice.model_drama_3"))}</option>
                <option value="s3-pro-free"${a.tts_model === "s3-pro-free" ? " selected" : ""}>${escape(t("voice.model_s3_pro_free"))}</option>
              </select>
            </label>
            <label data-voice-latency>${escape(t("voice.latency"))}
              <select name="tts_latency">
                <option value="balanced"${a.tts_latency === "balanced" ? " selected" : ""}>${escape(t("voice.latency_balanced"))}</option>
                <option value="low"${a.tts_latency === "low" ? " selected" : ""}>${escape(t("voice.latency_low"))}</option>
                <option value="normal"${a.tts_latency === "normal" ? " selected" : ""}>${escape(t("voice.latency_normal"))}</option>
              </select>
            </label>
          </div>

          <div class="stack compact">
            <div class="model-field">
              <label>${escape(t("voice.voice_id"))}
                <input name="voice_id" maxlength="128" value="${escape(a.voice_id)}" placeholder="${escape(t("voice.voice_id_hint"))}" spellcheck="false" autocomplete="off">
              </label>
              <div class="row">
                <button type="button" class="secondary" data-settings="browse-voices" aria-controls="voice-catalog" aria-expanded="${this.voiceCatalogOpen}">${escape(t("voice.browse"))}</button>
                <button type="button" class="secondary" data-settings="preview-voice">${icon("volume-2")}<span>${escape(t("voice.preview"))}</span></button>
              </div>
            </div>
            <input type="hidden" name="voice_name" value="${escape(a.voice_name)}">
            <p class="muted" id="voice-selected-label">${escape(a.voice_name || (a.voice_id ? a.voice_id : t("voice.default_voice")))}${a.voice_id ? ` · <button type="button" class="inline-link" data-settings="clear-voice-id">${escape(t("voice.voice_clear"))}</button>` : ""}</p>
            <div id="voice-catalog" class="stack compact voice-catalog"${this.voiceCatalogOpen ? "" : " hidden"}>
              <div class="row spread wrap">
                <div class="mode-toggle" role="group" aria-label="${escape(t("voice.browse"))}">
                  <button type="button" data-settings="voice-scope" data-id="licensed" aria-pressed="${this.voiceCatalogScope === "licensed"}">${escape(t("voice.catalog_licensed"))}</button>
                  <button type="button" data-settings="voice-scope" data-id="community" aria-pressed="${this.voiceCatalogScope === "community"}">${escape(t("voice.catalog_community"))}</button>
                  <button type="button" data-settings="voice-scope" data-id="mine" aria-pressed="${this.voiceCatalogScope === "mine"}">${escape(t("voice.catalog_mine"))}</button>
                </div>
                <input id="voice-catalog-filter" type="search" value="${escape(this.voiceCatalogQuery)}" placeholder="${escape(t("voice.catalog_filter"))}" autocomplete="off">
              </div>
              <p id="voice-catalog-status" class="muted" role="status" aria-atomic="true"></p>
              <div id="voice-catalog-results" class="model-results" role="group" aria-label="${escape(t("voice.browse"))}"></div>
            </div>
          </div>

          <label class="range-field">
            <span id="voice-speed-label">${escape(t("voice.speed", { value: a.tts_speed.toFixed(2) }))}</span>
            <input type="range" name="tts_speed" min="0.7" max="1.5" step="0.05" value="${a.tts_speed.toFixed(2)}">
          </label>

          <details class="capabilities" data-drama-only>
            <summary>${escape(t("voice.advanced_drama"))}</summary>
            <div class="stack compact">
              <label class="range-field">
                <span id="voice-temp-label">${escape(t("voice.drama_temp", { value: a.drama_temperature.toFixed(2) }))}</span>
                <input type="range" name="drama_temperature" min="0" max="1" step="0.05" value="${a.drama_temperature.toFixed(2)}">
              </label>
              <label class="range-field">
                <span id="voice-topp-label">${escape(t("voice.drama_top_p", { value: a.drama_top_p.toFixed(2) }))}</span>
                <input type="range" name="drama_top_p" min="0" max="1" step="0.05" value="${a.drama_top_p.toFixed(2)}">
              </label>
            </div>
          </details>

          <h2 class="general-section">${escape(t("voice.devices_section"))}</h2>
          ${permWarn}
          <div class="field-pair">
            <label>${escape(t("voice.input_device"))}
              <select name="input_device" id="voice-input-device">${inputOpts}</select>
            </label>
            <label>${escape(t("voice.output_device"))}
              <select name="output_device" id="voice-output-device">${outputOpts}</select>
            </label>
          </div>
          <div class="row wrap mic-test-row">
            <button type="button" class="secondary" data-settings="toggle-mic-test" aria-pressed="false">${icon("mic")}<span>${escape(t("voice.mic_test"))}</span></button>
            <canvas id="mic-test-canvas" class="mic-test-canvas" aria-hidden="true"></canvas>
          </div>

          <div class="form-actions">
            <button class="primary" type="submit">${escape(t("voice.save"))}</button>
          </div>
        </form>
      </div>`;

    this.syncVoiceModelFields();
    if (this.voiceCatalogOpen) this.renderVoiceCatalogItems();
    void this.refreshAudioDevices();
  }

  private audioDeviceOptions(kind: "input" | "output", selected: string): string {
    const list = kind === "input" ? (this.audioDevices?.inputs ?? []) : (this.audioDevices?.outputs ?? []);
    const hasSelected = !selected || list.some((d) => d.id === selected);
    const items = [
      `<option value=""${!selected ? " selected" : ""}>${escape(t("voice.default_device"))}</option>`,
      ...list.map((dev) =>
        `<option value="${escape(dev.id)}"${dev.id === selected ? " selected" : ""}>${escape(dev.name)}</option>`),
    ];
    if (!hasSelected && selected) {
      items.push(`<option value="${escape(selected)}" selected>${escape(selected)}</option>`);
    }
    return items.join("");
  }

  private async refreshAudioDevices() {
    const gen = this.renderGeneration;
    try {
      const devices = await invoke<AudioDevices>("list_audio_devices");
      if (!this.dialog.open || this.renderGeneration !== gen || this.tab !== "voice") return;
      this.audioDevices = devices;
      const inSel = this.content.querySelector<HTMLSelectElement>("#voice-input-device");
      const outSel = this.content.querySelector<HTMLSelectElement>("#voice-output-device");
      if (inSel) {
        const cur = inSel.value;
        inSel.innerHTML = this.audioDeviceOptions("input", cur);
        inSel.value = cur;
        for (const opt of inSel.options) opt.defaultSelected = opt.value === (this.settings.audio.input_device ?? "");
      }
      if (outSel) {
        const cur = outSel.value;
        outSel.innerHTML = this.audioDeviceOptions("output", cur);
        outSel.value = cur;
        for (const opt of outSel.options) opt.defaultSelected = opt.value === (this.settings.audio.output_device ?? "");
      }
    } catch {
      // Non-fatal: keep "System default" selectable
    }
  }

  private syncVoiceModelFields() {
    const form = this.content.querySelector<HTMLFormElement>('[data-form="voice"]');
    if (!form) return;
    const model = required<HTMLSelectElement>('[name="tts_model"]', form).value as FishTtsModel;
    const latencyWrap = form.querySelector<HTMLElement>("[data-voice-latency]");
    const latencySel = form.querySelector<HTMLSelectElement>('[name="tts_latency"]');
    const isFree = model === "s3-pro-free";
    if (latencyWrap) latencyWrap.hidden = isFree;
    if (latencySel && isFree && latencySel.value === "low") latencySel.value = "balanced";
    const dramaWrap = form.querySelector<HTMLElement>("[data-drama-only]");
    if (dramaWrap) dramaWrap.hidden = model !== "drama-3";

    const selectedMode = form.querySelector<HTMLInputElement>('input[name="dictation_mode"]:checked')?.value as DictationMode | undefined;
    const autoWrap = form.querySelector<HTMLElement>("[data-auto-stop-only]");
    if (autoWrap) autoWrap.hidden = selectedMode !== "auto_stop";
  }

  private async loadVoiceCatalog(page: number, append: boolean) {
    const token = ++this.voiceCatalogRequest;
    const status = this.content.querySelector<HTMLElement>("#voice-catalog-status");
    if (status) status.textContent = t("voice.catalog_loading");
    try {
      const result = await invoke<VoiceCatalogPage>("list_fish_voices", {
        query: this.voiceCatalogQuery,
        language: null,
        selfOnly: this.voiceCatalogScope === "mine",
        licensedOnly: this.voiceCatalogScope === "licensed",
        page,
      });
      if (token !== this.voiceCatalogRequest || !this.dialog.open || this.tab !== "voice") return;
      this.voiceCatalogPage = result.page;
      this.voiceCatalogHasMore = result.has_more;
      this.voiceCatalogItems = append ? [...this.voiceCatalogItems, ...result.items] : result.items;
      this.renderVoiceCatalogItems();
      if (status) status.textContent = "";
    } catch (error) {
      if (token !== this.voiceCatalogRequest || !this.dialog.open || this.tab !== "voice") return;
      if (status) status.textContent = errorText(error);
    }
  }

  private renderVoiceCatalogItems() {
    const results = this.content.querySelector<HTMLElement>("#voice-catalog-results");
    if (!results) return;
    const currentId = this.content.querySelector<HTMLInputElement>('[data-form="voice"] [name="voice_id"]')?.value.trim() ?? "";
    if (!this.voiceCatalogItems.length) {
      results.innerHTML = `<p class="muted">${escape(t("voice.catalog_empty"))}</p>`;
      return;
    }
    const rows = this.voiceCatalogItems.map((voice) => {
      const langs = voice.languages.length ? ` · ${voice.languages.join(", ")}` : "";
      const selected = voice.id === currentId;
      return `<button type="button" data-settings="pick-voice" data-id="${escape(voice.id)}" data-name="${escape(voice.title)}" aria-pressed="${selected}">
        <span>${escape(voice.title)}</span>
        <small>${escape(`${voice.id.slice(0, 12)}${langs}`)}</small>
      </button>`;
    }).join("");
    const more = this.voiceCatalogHasMore
      ? `<button type="button" class="quiet" data-settings="voice-catalog-more">${escape(t("voice.catalog_more"))}</button>`
      : "";
    results.innerHTML = rows + more;
  }

  private shortcutText() {
    const detail = messageText(this.shortcut.detail);
    return this.shortcut.effective ? `${displayShortcut(this.shortcut.effective)} · ${detail}` : detail;
  }

  private renderGeneral(shortcut = this.shortcut.requested) {
    const placeholder = isMac() ? "Control+Option+Space" : "Ctrl+Alt+Space";
    this.content.innerHTML = `
      <div class="stack general-settings">
        <section class="stack compact">
          <h2>${escape(t("general.interface"))}</h2>
          <label>${escape(t("general.language"))}
            <select id="interface-language">
              <option value="en" lang="en">${escape(t("language.english"))}</option>
              <option value="es" lang="es">${escape(t("language.spanish"))}</option>
            </select>
          </label>
        </section>
        <form data-form="shortcut" class="stack general-section">
          <h2>${escape(t("general.shortcut"))}</h2>
          <div class="shortcut-field">
            <label>${escape(t("general.shortcut"))}
              <input name="shortcut" required value="${escape(this.shortcut.requested)}" placeholder="${placeholder}">
            </label>
            <button type="button" class="secondary" data-settings="record-shortcut" aria-pressed="false">${icon("keyboard")}<span>${escape(t("general.shortcut_record"))}</span></button>
          </div>
          <p id="current-shortcut" class="muted" role="status">${escape(this.shortcutText())}</p>
          <div class="form-actions"><button class="primary" type="submit">${escape(t("general.shortcut_save"))}</button></div>
        </form>
        <section id="updates-section" class="stack compact general-section"></section>
        <section class="stack compact general-section general-danger">
          <h2>${escape(t("general.application"))}</h2>
          <p class="muted">${escape(t("general.quit_detail"))}</p>
          <div class="form-actions"><button class="quiet danger" type="button" data-settings="quit">${escape(t("native.quit"))}</button></div>
        </section>
      </div>`;
    required<HTMLSelectElement>("#interface-language", this.content).value = this.settings.language;
    required<HTMLInputElement>('[name="shortcut"]', this.content).value = shortcut;
    this.renderUpdatesSection();
  }

  private renderUpdatesSection() {
    const section = this.content.querySelector<HTMLElement>("#updates-section");
    if (!section) return;
    const focusedAction = document.activeElement instanceof HTMLElement && section.contains(document.activeElement)
      ? (document.activeElement.dataset.settings ?? document.activeElement.id)
      : null;
    const notesWasOpen = Boolean(section.querySelector<HTMLDetailsElement>(".release-notes")?.open);
    const snap = this.updateSnapshot;
    const installLabel = t(installKindKeys[snap.install_kind]);
    const meta = t("update.version_meta", { version: snap.current_version, install: installLabel });
    const reason = snap.capability_reason ? `<p class="muted">${escape(messageText(snap.capability_reason))}</p>` : "";
    const autoCheckControl = snap.capability !== "dev_disabled"
      ? `<label class="check"><input type="checkbox" id="auto-update-check" ${this.settings.updates.auto_check ? "checked" : ""}> ${escape(t("update.auto_check"))}</label>`
      : "";

    let statusHtml = "";
    let progressHtml = "";
    let notesUpdate: AvailableUpdate | null = null;
    let actionsHtml = "";

    const renderManualActions = (update: AvailableUpdate, primaryDownload: boolean) => {
      const downloadClass = primaryDownload ? "primary" : "quiet";
      const copyCmd = update.manual_command
        ? `<button type="button" class="quiet" data-settings="update-copy-cmd">${icon("copy")}<span>${escape(t("update.copy_command"))}</span></button>`
        : "";
      return `<button type="button" class="${downloadClass}" data-settings="update-open-release">${icon("external-link")}<span>${escape(t("update.download_github", { version: update.version }))}</span></button>${copyCmd}`;
    };

    const st = snap.state;
    if (st.status === "idle") {
      actionsHtml = snap.capability === "dev_disabled"
        ? ""
        : `<button type="button" class="secondary" data-settings="update-check">${icon("refresh-cw")}<span>${escape(t("update.check_now"))}</span></button>`;
    } else if (st.status === "checking") {
      statusHtml = `<p class="muted" role="status">${escape(t("update.checking"))}</p>`;
      actionsHtml = `<button type="button" class="secondary" data-settings="update-check" disabled aria-busy="true">${icon("refresh-cw")}<span>${escape(t("update.checking"))}</span></button>`;
    } else if (st.status === "up_to_date") {
      statusHtml = `<p class="muted" role="status">${escape(t("update.up_to_date"))}</p>`;
      actionsHtml = `<button type="button" class="secondary" data-settings="update-check">${icon("refresh-cw")}<span>${escape(t("update.check_now"))}</span></button>`;
    } else if (st.status === "available") {
      notesUpdate = st.update;
      const canSelf = snap.capability === "self_update";
      statusHtml = `<p class="muted" role="status">${escape(t(canSelf ? "update.available_detail" : "update.available_notify", { version: st.update.version }))}</p>`;
      const skipBtn = st.update.skipped
        ? ""
        : `<button type="button" class="quiet" data-settings="update-skip" data-id="${escape(st.update.version)}">${escape(t("update.skip", { version: st.update.version }))}</button>`;
      if (canSelf) {
        actionsHtml = `<button type="button" class="primary" data-settings="update-install">${icon("download")}<span>${escape(t("update.install"))}</span></button>${renderManualActions(st.update, false)}${skipBtn}`;
      } else {
        actionsHtml = `${renderManualActions(st.update, true)}${skipBtn}`;
      }
    } else if (st.status === "downloading") {
      notesUpdate = st.update;
      const total = st.total_bytes ?? null;
      if (total && total > 0) {
        const pct = Math.min(100, Math.round((st.downloaded_bytes / total) * 100));
        statusHtml = `<p class="muted" role="status">${escape(t("update.downloading", { version: st.update.version, percent: pct }))} (${escape(formatBytes(st.downloaded_bytes))} / ${escape(formatBytes(total))})</p>`;
        progressHtml = `<progress class="update-progress" max="100" value="${pct}"></progress>`;
      } else {
        statusHtml = `<p class="muted" role="status">${escape(t("update.downloading_bytes", { version: st.update.version, downloaded: formatBytes(st.downloaded_bytes) }))}</p>`;
        progressHtml = `<progress class="update-progress"></progress>`;
      }
      actionsHtml = `<button type="button" class="quiet" data-settings="update-cancel">${escape(t("app.cancel"))}</button>`;
    } else if (st.status === "installing") {
      notesUpdate = st.update;
      statusHtml = `<p class="muted" role="status">${escape(t("update.installing", { version: st.update.version }))}</p>`;
      progressHtml = `<progress class="update-progress"></progress>`;
    } else if (st.status === "ready_to_restart") {
      notesUpdate = st.update;
      statusHtml = `<p class="muted" role="status">${escape(t("update.ready_detail", { version: st.update.version }))}</p>`;
      actionsHtml = `<button type="button" class="primary" data-settings="update-restart" data-id="${escape(st.update.version)}">${escape(t("update.restart"))}</button>
        <button type="button" class="quiet" data-settings="close">${escape(t("update.later"))}</button>`;
    } else if (st.status === "error") {
      statusHtml = `<p class="muted error" role="alert">${escape(messageText(st.message))}</p>`;
      const checkBtn = snap.capability === "dev_disabled"
        ? ""
        : `<button type="button" class="secondary" data-settings="update-check">${icon("refresh-cw")}<span>${escape(t("update.check_now"))}</span></button>`;
      if (st.fallback_update) {
        notesUpdate = st.fallback_update;
        actionsHtml = `${checkBtn}${renderManualActions(st.fallback_update, false)}`;
      } else {
        actionsHtml = checkBtn;
      }
    }

    const notesMarkup = notesUpdate && notesUpdate.notes.trim()
      ? `<details class="release-notes"${notesWasOpen ? " open" : ""}>
          <summary>${escape(t("update.release_notes", { version: notesUpdate.version }))}</summary>
          <div class="release-notes-body answer">${this.renderNotes(notesUpdate.notes)}</div>
        </details>`
      : "";

    section.innerHTML = `
      <h2>${escape(t("update.section"))}</h2>
      <p class="muted">${escape(meta)}</p>
      ${autoCheckControl}
      ${reason}
      ${statusHtml}
      ${progressHtml}
      ${notesMarkup}
      ${actionsHtml ? `<div class="form-actions">${actionsHtml}</div>` : ""}`;

    if (focusedAction) {
      const restore = section.querySelector<HTMLElement>(`[data-settings="${CSS.escape(focusedAction)}"]`)
        ?? section.querySelector<HTMLElement>(`#${CSS.escape(focusedAction)}`);
      if (restore && !(restore instanceof HTMLButtonElement && restore.disabled)) {
        restore.focus({ preventScroll: true });
      }
    }
  }

  private async changeAutoUpdate(input: HTMLInputElement) {
    const enabled = input.checked;
    await this.runScoped("auto-update", null, async (isCurrent) => {
      const value = await invoke<Settings>("set_auto_update_check", { enabled });
      this.replaceSettings(value);
      if (isCurrent()) this.setStatus(t("update.auto_check_saved"));
    });
    if (input.isConnected) input.checked = this.settings.updates.auto_check;
  }

  private async changeLanguage(input: HTMLSelectElement) {
    const language = input.value as Language;
    await this.runScoped("language", null, async (isCurrent) => {
      const value = await invoke<Settings>("set_language", { language });
      const shortcut = this.content.querySelector<HTMLInputElement>('[name="shortcut"]')?.value;
      const restoreFocus = document.activeElement === input;
      this.replaceSettings(value);
      if (!isCurrent()) return;
      if (this.tab === "general") {
        this.renderGeneral(shortcut);
        if (restoreFocus) required("#interface-language", this.content).focus();
      } else this.render();
      this.setStatus(t("general.language_saved"));
    });
    if (input.isConnected) input.value = this.settings.language;
  }

  private renderConnections() {
    this.models = [];
    const active = this.settings.profiles.find((profile) => profile.id === this.editing);
    const options = this.settings.profiles.map((profile) => {
      const isSelectedInChat = profile.id === this.settings.selected_profile;
      const missingKey = profile.auth !== "none" && profile.key_state === "missing";
      const sessionKey = profile.auth !== "none" && profile.key_state === "session";
      const meta = missingKey
        ? `${escape(providerName(profile.provider))} · <span class="warn-text">${escape(t("connection.key_missing_short"))}</span>`
        : sessionKey
          ? `${escape(providerName(profile.provider))} · ${escape(t("connection.key_session_short"))}`
          : escape(providerName(profile.provider));
      return `<button type="button" class="connection-choice" data-settings="edit-profile" data-id="${escape(profile.id)}" aria-pressed="${profile.id === active?.id}">
        <span class="connection-choice-head"><span>${escape(profile.name)}</span>${isSelectedInChat ? `<span class="badge">${escape(t("connection.active_badge"))}</span>` : ""}</span>
        <small>${meta}</small>
      </button>`;
    }).join("");
    const provider = active?.provider ?? "open_ai";
    const auth = active?.auth ?? "bearer";
    const checked = (value?: boolean) => value ? " checked" : "";
    this.content.innerHTML = `
    <div class="connection-layout">
      <div class="connection-list" role="group" aria-label="${escape(t("connection.list"))}">
        ${options}
        <button type="button" class="quiet add-connection" data-settings="new-profile" aria-pressed="${!active}">${icon("plus")} ${escape(t("connection.new"))}</button>
      </div>
      <form data-form="profile" class="connection-form">
        <div class="connection-fields stack">
        <h2>${active ? escape(active.name) : escape(t("connection.new"))}</h2>
        <div class="field-pair">
          <label>${escape(t("connection.provider"))} <select name="provider">${providers.map((type) =>
            `<option value="${type}" ${type === provider ? "selected" : ""}>${escape(providerName(type))}</option>`).join("")}</select></label>
          <label>${escape(t("connection.name"))} <input name="name" placeholder="${escape(providerName(provider))}" value="${escape(active?.name)}" maxlength="96"></label>
        </div>
        <label data-compatible>${escape(t("connection.base_url"))} <input name="base_url" type="url" value="${escape(active?.base_url)}" placeholder="https://gateway.example.com/v1"></label>
        <div class="field-pair" data-compatible>
          <label>${escape(t("connection.api_format"))} <select name="dialect"><option value="chat_completions">Chat Completions</option><option value="responses" ${active?.dialect === "responses" ? "selected" : ""}>Responses</option></select></label>
          <label>${escape(t("connection.auth"))} <select name="auth">
            <option value="bearer">${escape(t("connection.bearer"))}</option>
            <option value="header" ${auth === "header" ? "selected" : ""}>${escape(t("connection.custom_header"))}</option>
            <option value="none" ${auth === "none" ? "selected" : ""}>${escape(t("connection.auth_none"))}</option>
          </select></label>
        </div>
        <label data-header>${escape(t("connection.header"))} <input name="key_header" value="${escape(active?.key_header)}" placeholder="api-key"></label>
        <label class="check" data-compatible><input type="checkbox" name="stream"${checked(active?.stream ?? true)}> ${escape(t("connection.stream"))}</label>
        <label data-anthropic>${escape(t("connection.workspace"))} <input name="workspace_id" value="${escape(active?.workspace_id)}" placeholder="${escape(t("connection.workspace_hint"))}"></label>
        <div class="stack compact" data-credential>
          <label>${escape(t("connection.key"))} <input name="key" type="password" autocomplete="new-password" spellcheck="false" placeholder="${escape(t(keyNames[active?.key_state ?? "missing"]))}"></label>
          <label class="check"><input name="session_only" type="checkbox"${checked(active?.key_state === "session")}> ${escape(t("connection.key_session_option"))}</label>
          ${active && active.key_state !== "missing" ? `<label class="check"><input name="clear_key" type="checkbox"> ${escape(t("connection.key_remove"))}</label>` : ""}
        </div>
        <div class="stack compact">
          <div class="model-field">
            <label>${escape(t("connection.model"))} <input name="model" required maxlength="256" value="${escape(active?.model)}" placeholder="${escape(t("connection.model_hint"))}" spellcheck="false" autocomplete="off"></label>
            <button type="button" class="secondary" data-settings="load-models" aria-controls="model-catalog" aria-expanded="false">${escape(t("catalog.load"))}</button>
          </div>
          <p id="model-status" class="muted" role="status" aria-atomic="true"></p>
          <div id="model-catalog" class="stack compact" hidden>
            <label>${escape(t("catalog.filter"))} <input id="model-filter" type="search" placeholder="${escape(t("catalog.filter_hint"))}" autocomplete="off"></label>
            <div id="model-results" class="model-results" role="group" aria-label="${escape(t("catalog.results"))}"></div>
          </div>
        </div>
        <details class="capabilities">
          <summary>${escape(t("connection.options"))}</summary>
          <p class="muted">${escape(t("connection.options_hint"))}</p>
          <label class="check"><input type="checkbox" name="vision"${checked(active?.capabilities.vision)}> ${escape(t("connection.vision"))}</label>
          <label class="check"><input type="checkbox" name="functions"${checked(active?.capabilities.functions)}> ${escape(t("connection.functions"))}</label>
          <label class="check" data-native><input type="checkbox" name="hosted_search"${checked(active?.capabilities.hosted_search)}> ${escape(t("connection.hosted_search"))}</label>
          <label class="check" data-native><input type="checkbox" name="vision_search"${checked(active?.capabilities.vision_search)}> ${escape(t("connection.vision_search"))}</label>
          <label class="check"><input type="checkbox" name="vision_functions"${checked(active?.capabilities.vision_functions)}> ${escape(t("connection.vision_functions"))}</label>
        </details>
        </div>
        <div class="form-actions connection-actions">
          <button type="submit" class="primary">${escape(t("connection.save"))}</button>
          <button type="button" class="quiet" data-settings="test-profile">${escape(t("connection.test"))}</button>
          ${active ? `<button type="button" class="quiet danger" data-settings="remove-profile">${escape(t("connection.remove"))}</button>` : ""}
        </div>
      </form>
    </div>`;
    this.connectionFields();
  }

  private connectionFields() {
    const form = this.content.querySelector<HTMLFormElement>('[data-form="profile"]');
    if (!form) return;
    const provider = required<HTMLSelectElement>('[name="provider"]', form).value as Provider;
    const auth = required<HTMLSelectElement>('[name="auth"]', form).value;
    const compatible = provider === "compatible";
    const show = (flag: string, visible: boolean) => {
      for (const element of form.querySelectorAll<HTMLElement>(`[data-${flag}]`)) {
        element.hidden = !visible;
        element.querySelectorAll<HTMLInputElement | HTMLSelectElement>("input, select").forEach((input) => input.disabled = !visible);
      }
    };
    show("compatible", compatible);
    show("header", compatible && auth === "header");
    show("anthropic", provider === "anthropic");
    show("native", supportsHostedSearch(provider));
    show("credential", !compatible || auth !== "none");
    required<HTMLInputElement>('[name="name"]', form).placeholder = providerName(provider);
  }

  private connectionDraft(data: FormData) {
    const field = (name: string) => String(data.get(name) ?? "");
    const previous = this.settings.profiles.find((profile) => profile.id === this.editing);
    const provider = field("provider") as Provider;
    const dialects: Record<Provider, Dialect> = {
      open_ai: "responses", anthropic: "messages", open_router: "chat_completions",
      compatible: field("dialect") as Dialect,
    };
    const profile: Profile = {
      id: previous?.id ?? "",
      provider,
      name: field("name").trim() || providerName(provider),
      model: field("model"),
      base_url: field("base_url"),
      dialect: dialects[provider],
      auth: provider === "compatible" ? field("auth") as Auth : "bearer",
      key_header: field("key_header"),
      workspace_id: field("workspace_id"),
      stream: provider !== "compatible" || data.has("stream"),
      capabilities: {
        vision: data.has("vision"), functions: data.has("functions"),
        hosted_search: data.has("hosted_search"), vision_search: data.has("vision_search"),
        vision_functions: data.has("vision_functions"),
      },
      tools: previous?.tools ?? { web_search: true, read_attachment: true },
      key_state: previous?.key_state ?? "missing",
    };
    return { profile, key: field("key").trim() || null, sessionOnly: data.has("session_only"), clearKey: data.has("clear_key") };
  }

  private resetModels() {
    this.catalogRequest += 1;
    this.models = [];
    const button = this.content.querySelector<HTMLButtonElement>('[data-settings="load-models"]');
    if (!button) return;
    button.removeAttribute("aria-disabled");
    button.removeAttribute("aria-busy");
    button.setAttribute("aria-expanded", "false");
    required("#model-catalog", this.content).hidden = true;
    required("#model-status", this.content).textContent = "";
  }

  private async loadModels(button: HTMLButtonElement) {
    const form = button.form;
    if (!form || button.getAttribute("aria-disabled") === "true") return;
    this.setStatus();
    this.resetModels();
    const request = this.catalogRequest;
    const { profile, key, clearKey } = this.connectionDraft(new FormData(form));
    const status = required("#model-status", form);
    status.textContent = t("catalog.loading");
    button.setAttribute("aria-disabled", "true");
    button.setAttribute("aria-busy", "true");

    const models = await invoke<CatalogModel[]>("list_models", { profile, key, clearKey }).catch(() => []);
    if (request !== this.catalogRequest || !form.isConnected || !this.dialog.open) return;
    button.removeAttribute("aria-disabled");
    button.removeAttribute("aria-busy");
    if (!models.length) {
      status.textContent = t("catalog.manual");
      return;
    }
    this.models = models;
    const filter = required<HTMLInputElement>("#model-filter", form);
    filter.value = "";
    this.renderModelMatches("");
    const catalog = required("#model-catalog", form);
    catalog.hidden = false;
    button.setAttribute("aria-expanded", "true");
    if (document.activeElement === button) {
      filter.focus({ preventScroll: true });
      catalog.scrollIntoView({ block: "nearest" });
    }
  }

  private renderModelMatches(query: string) {
    const trimmed = query.trim();
    const words = trimmed ? trimmed.toLowerCase().split(/\s+/) : [];
    const filtered = words.length
      ? this.models.filter((model) => {
          const nameAndId = `${model.name} ${model.id}`.toLowerCase();
          return words.every((word) => nameAndId.includes(word));
        })
      : this.models;
    const visible = filtered.slice(0, MAX_VISIBLE_MODELS);
    const currentModel = this.content.querySelector<HTMLInputElement>('[name="model"]')?.value.trim() ?? "";
    const status = this.content.querySelector("#model-status");
    if (status) {
      if (filtered.length > MAX_VISIBLE_MODELS) {
        status.textContent = t("catalog.showing_subset", { shown: visible.length, total: filtered.length });
      } else if (trimmed) {
        status.textContent = t(filtered.length === 1 ? "catalog.matches_one" : "catalog.matches_many", { count: filtered.length });
      } else {
        status.textContent = t(this.models.length === 1 ? "catalog.count_one" : "catalog.count_many", { count: this.models.length });
      }
    }
    const subsetNote = filtered.length > MAX_VISIBLE_MODELS
      ? `<p class="muted catalog-note">${escape(t("catalog.showing_subset", { shown: visible.length, total: filtered.length }))}</p>`
      : "";
    required("#model-results", this.content).innerHTML = (visible.map(({ id, name }) =>
      `<button type="button" class="connection-choice" data-settings="choose-model" data-id="${escape(id)}" aria-pressed="${id === currentModel}">
        <span>${escape(name)}</span>${id === name ? "" : `<small>${escape(id)}</small>`}
      </button>`).join("") + subsetNote) || `<p class="muted">${escape(t("catalog.empty"))}</p>`;
  }

  private renderSkillReferencesMarkup(references: string[]): string {
    if (!references.length) return `<p class="muted">${escape(t("skill.no_references"))}</p>`;
    return `<ul class="skill-ref-list">${references.map((filename) => `
      <li class="skill-ref-chip">
        <span>${escape(filename)}</span>
        <button type="button" class="mini danger" data-settings="remove-reference" data-id="${escape(filename)}" aria-label="${escape(t("skill.reference_remove", { name: filename }))}" title="${escape(t("skill.reference_remove", { name: filename }))}">${icon("x")}</button>
      </li>`).join("")}</ul>`;
  }

  private renderSkillLibraryItems() {
    const container = this.content.querySelector("#skill-library-list");
    if (!container) return;
    const query = this.skillFilter.trim().toLowerCase();
    const list = query
      ? this.skills.filter((skill) => `${skill.name} ${skill.description}`.toLowerCase().includes(query))
      : this.skills;
    const entries = list.map((skill) => {
      const refSuffix = skill.references.length
        ? ` · ${t(skill.references.length === 1 ? "app.ref_count_one" : "app.ref_count_many", { count: skill.references.length })}`
        : "";
      return `<section class="skill-entry">
        <div class="row spread"><strong>${escape(skill.name)}</strong><span class="muted">${escape(t(skill.enabled ? "skill.enabled" : "skill.disabled"))}${escape(refSuffix)}</span></div>
        <p>${escape(skill.description)}</p>
        <div class="row wrap">
          ${skill.enabled ? `<button type="button" class="quiet" data-settings="use-skill" data-id="${escape(skill.name)}">${escape(t("skill.use"))}</button>` : ""}
          <button type="button" class="quiet" data-settings="edit-skill" data-id="${escape(skill.name)}">${escape(t("skill.edit"))}</button>
          <button type="button" class="quiet" data-settings="duplicate-skill" data-id="${escape(skill.name)}">${escape(t("skill.duplicate"))}</button>
          <button type="button" class="quiet" data-settings="toggle-skill" data-id="${escape(skill.name)}">${escape(t(skill.enabled ? "skill.disable" : "skill.enable"))}</button>
          <button type="button" class="quiet" data-settings="export-skill" data-id="${escape(skill.name)}">${escape(t("skill.export"))}</button>
          <button type="button" class="quiet danger" data-settings="delete-skill" data-id="${escape(skill.name)}">${icon("trash-2")}${escape(t("skill.delete"))}</button>
        </div>
      </section>`;
    }).join("");
    container.innerHTML = entries || `<p class="muted">${escape(t(query ? "catalog.empty" : "skill.empty"))}</p>`;
  }

  private renderSkills() {
    if (this.skillFile) {
      const entry = this.skillFile;
      const loaded = this.skills.find((skill) => skill.name === entry.name);
      const parsed = this.skillMode === "structured" ? parseSkillMarkdown(entry.markdown) : null;
      const mode: SkillEditorMode = parsed ? "structured" : "raw";
      this.skillMode = mode;
      const isExisting = Boolean(entry.revision);
      const fieldsMarkup = mode === "structured" && parsed ? `
        <label>${escape(t("skill.name_label"))}
          <input name="skill_name" required maxlength="64" pattern="[a-z0-9]+(-[a-z0-9]+)*" value="${escape(parsed.name)}" ${isExisting ? "readonly" : ""} spellcheck="false" autocomplete="off">
          <span class="muted">${escape(t(isExisting ? "skill.name_readonly_hint" : "skill.name_hint"))}</span>
        </label>
        <label>
          <span class="row spread"><span>${escape(t("skill.description_label"))}</span><span id="skill-desc-count" class="muted">${parsed.description.length} / 1,024</span></span>
          <input name="skill_description" required maxlength="1024" value="${escape(parsed.description)}" placeholder="${escape(t("skill.description_hint"))}">
        </label>
        <label>${escape(t("skill.body_label"))}
          <textarea name="skill_body" class="markdown-editor" rows="10" spellcheck="true" required>${escape(parsed.body)}</textarea>
        </label>` : `
        ${this.skillRawFallbackNotice ? `<p class="muted">${escape(t("skill.raw_fallback"))}</p>` : ""}
        <label>SKILL.md <textarea name="markdown" class="markdown-editor" rows="12" spellcheck="false" required>${escape(entry.markdown)}</textarea></label>`;
      this.content.innerHTML = `
      <form data-form="skill" class="stack">
        <div class="row spread wrap">
          <h2>${isExisting ? escape(t("skill.edit_named", { name: entry.name })) : escape(t("skill.new"))}</h2>
          <div class="row wrap">
            <div class="mode-toggle" role="group" aria-label="${escape(t("skill.editor_mode"))}">
              <button type="button" class="quiet" data-settings="skill-mode" data-id="structured" aria-pressed="${mode === "structured"}">${escape(t("skill.mode_structured"))}</button>
              <button type="button" class="quiet" data-settings="skill-mode" data-id="raw" aria-pressed="${mode === "raw"}">${escape(t("skill.mode_raw"))}</button>
            </div>
            <button type="button" class="quiet" data-settings="skills-back">${escape(t("skill.back"))}</button>
          </div>
        </div>
        ${fieldsMarkup}
        <p class="muted">${escape(t("skill.instructions"))}</p>
        ${loaded ? `<section class="stack compact skill-references">
          <div class="row spread wrap">
            <h3>${escape(t("skill.references_heading"))}</h3>
            <button type="button" class="quiet" data-settings="add-reference">${icon("plus")} ${escape(t("native.reference_title"))}</button>
          </div>
          <div data-skill-references>${this.renderSkillReferencesMarkup(loaded.references)}</div>
        </section>` : ""}
        <div class="form-actions"><button type="submit" class="primary">${escape(t("skill.save"))}</button></div>
      </form>`;
      return;
    }
    this.content.innerHTML = `
      <div class="stack">
        <div class="row spread wrap">
          <h2>${escape(t("skill.library"))}</h2>
          <div class="row wrap">
            <button type="button" class="quiet" data-settings="import-skill">${escape(t("skill.import"))}</button>
            <button type="button" class="primary" data-settings="new-skill">${icon("plus")} ${escape(t("skill.new"))}</button>
          </div>
        </div>
        ${this.skills.length ? `<input id="settings-skill-filter" type="search" value="${escape(this.skillFilter)}" placeholder="${escape(t("app.find_skill"))}" aria-label="${escape(t("app.filter_skills"))}">` : ""}
        <div id="skill-library-list" class="stack"></div>
      </div>`;
    this.renderSkillLibraryItems();
  }

  private renderTools(id: string) {
    const active = this.settings.profiles.find((profile) => profile.id === id) ?? this.settings.profiles[0];
    const credentialProvider = active?.tools.search_provider ?? "brave";
    this.content.innerHTML = `
      <div class="stack">
        <h2>${escape(t("tools.title"))}</h2>
        <div id="tools-profile-section" class="stack"></div>
        <section class="stack search-credentials">
          <h2>${escape(t("tools.search_credentials"))}</h2>
          <label>${escape(t("tools.credential_provider"))}
            <select id="search-key-provider">${searchOptions(credentialProvider)}</select>
          </label>
          <div id="search-key-fields"></div>
        </section>
      </div>`;
    this.renderToolsProfile(active?.id ?? "");
    this.renderSearchKey(credentialProvider);
  }

  private renderToolsProfile(id: string) {
    const container = this.content.querySelector("#tools-profile-section");
    if (!container) return;
    const active = this.settings.profiles.find((profile) => profile.id === id) ?? this.settings.profiles[0];
    const selected = active?.tools.search_provider ?? null;
    container.innerHTML = active ? `
      <label>${escape(t("tools.connection"))} <select id="tools-profile">${this.settings.profiles.map((profile) =>
        `<option value="${escape(profile.id)}" ${profile.id === active.id ? "selected" : ""}>${escape(profile.name)}</option>`).join("")}</select></label>
      <form data-form="tools" class="stack">
        <div class="tool-row"><div><strong>${escape(t("tools.web_search"))}</strong>
          <p class="muted">${escape(t("tools.agent_search"))}</p></div>
          <label class="check"><input type="checkbox" name="web_search" ${active.tools.web_search ? "checked" : ""}> ${escape(t("tools.allow_search"))}</label></div>
        <label>${escape(t("tools.search_provider"))}
          <select name="search_provider" aria-describedby="search-route-detail">
            <option value="">${escape(t("tools.route_automatic"))}</option>
            ${searchOptions(selected)}
          </select>
        </label>
        <p id="search-route-detail" class="muted" role="status"></p>
        <div class="tool-row"><div><strong>${escape(t("tools.read"))}</strong><p class="muted">${escape(t(active.capabilities.functions ? "tools.read_range" : "tools.functions_required"))}</p></div>
          <label class="check"><input type="checkbox" name="read_attachment" ${active.tools.read_attachment ? "checked" : ""}> ${escape(t("tools.allow_read"))}</label></div>
        <div class="form-actions"><button type="submit" class="primary">${escape(t("tools.save"))}</button></div>
      </form>` : `<p class="muted">${escape(t("tools.no_connection"))}</p>`;
    this.updateSearchRouteDetails();
  }

  private updateSearchRouteDetails() {
    const choice = this.content.querySelector<HTMLSelectElement>('[name="search_provider"]');
    if (!choice) return null;
    const profileId = required<HTMLSelectElement>("#tools-profile", this.content).value;
    const profile = this.settings.profiles.find((candidate) => candidate.id === profileId);
    if (!profile) return null;
    const tools = {
      ...profile.tools,
      search_provider: (choice.value || null) as SearchProvider | null,
      web_search: required<HTMLInputElement>('[name="web_search"]', this.content).checked,
    };
    const route = searchRoute({ ...profile, tools }, false, this.settings.search_key_states);
    const messages = {
      off: "tools.route_off",
      functions: "tools.route_require_functions",
      key: "tools.route_missing",
      hosted: "tools.route_hosted",
      ready: "tools.route_configured",
    } as const;
    required("#search-route-detail", this.content).textContent = t(messages[route.state], { provider: route.name });
    return route;
  }

  private renderSearchKey(provider: SearchProvider) {
    const fields = this.content.querySelector("#search-key-fields");
    if (!fields) return;
    const state = this.settings.search_key_states[provider];
    fields.innerHTML = `
      <form data-form="search-key" data-provider="${provider}" class="stack">
        <label>${escape(t("tools.search_key", { provider: searchProviders[provider] }))}
          <input type="password" name="key" autocomplete="new-password" spellcheck="false" placeholder="${escape(t(keyNames[state]))}">
        </label>
        <label class="check"><input type="checkbox" name="session_only" ${state === "session" ? "checked" : ""}> ${escape(t("tools.session_only"))}</label>
        <div class="form-actions">
          <button type="submit" class="primary">${escape(t("tools.save_key"))}</button>
          ${state !== "missing" ? `<button class="quiet danger" type="button" data-settings="clear-search-key" data-id="${provider}">${escape(t("tools.remove_key"))}</button>` : ""}
        </div>
      </form>`;
  }

  private async onButton(button: HTMLButtonElement) {
    const action = button.dataset.settings;
    const id = button.dataset.id ?? "";
    if (action === "close") { await this.close(); return; }
    if (action === "tab") {
      await this.switchTab(button.dataset.tab as SettingsTab);
      return;
    }
    if (action === "record-shortcut") {
      if (this.recordingShortcut) {
        this.stopRecordingShortcut(true);
        this.setStatus();
      } else {
        this.recordingShortcut = true;
        this.setStatus();
        button.setAttribute("aria-pressed", "true");
        button.innerHTML = `${icon("keyboard")}<span>${escape(t("general.shortcut_listening"))}</span>`;
        button.focus();
      }
      return;
    }
    if (action === "edit-profile" || action === "new-profile") {
      if ((id || null) === this.editing) {
        required('[name="provider"]', this.content).focus();
        return;
      }
      if (this.hasCurrentEdits() && !await discardEdits()) return;
      this.editing = id || null;
      this.setStatus();
      this.render();
      required('[name="provider"]', this.content).focus();
      return;
    }
    if (action === "load-models") {
      await this.loadModels(button);
      return;
    }
    if (action === "choose-model") {
      const model = required<HTMLInputElement>('[name="model"]', this.content);
      model.value = id;
      this.resetModels();
      model.focus();
      return;
    }
    if (action === "new-skill") {
      if (this.hasCurrentEdits() && !await discardEdits()) return;
      this.openSkillEditor({ markdown: t("skill.starter"), revision: null, name: "" });
      return;
    }
    if (action === "skills-back") {
      await this.leaveSkillEditor();
      return;
    }
    if (action === "skill-mode" && this.skillFile) {
      const targetMode = id as SkillEditorMode;
      if (targetMode === this.skillMode) return;
      const current = this.currentSkillMarkdown();
      if (targetMode === "structured") {
        const parsed = parseSkillMarkdown(current);
        if (!parsed) {
          this.setStatus(t("error.skill_header"), true);
          return;
        }
        this.skillExtraLines = parsed.extraLines;
        this.skillRawFallbackNotice = false;
      }
      this.skillFile.markdown = current;
      this.skillMode = targetMode;
      this.setStatus();
      this.render();
      required(`[data-settings="skill-mode"][data-id="${targetMode}"]`, this.content).focus();
      return;
    }
    if (action === "test-profile") {
      const form = button.form;
      if (!form || !form.reportValidity()) return;
      const { profile, key, clearKey } = this.connectionDraft(new FormData(form));
      const originalText = button.textContent ?? t("connection.test");
      await this.runScoped("profile-test", button, async (isCurrent) => {
        button.textContent = t("connection.testing");
        this.setStatus(t("connection.testing"));
        await invoke("test_connection_draft", { profile, key, clearKey });
        if (isCurrent()) this.setStatus(t("connection.test_done"));
      }, true);
      if (button.isConnected) button.textContent = originalText;
      return;
    }
    if (action === "remove-profile" && this.editing) {
      await this.runScoped("profile-remove", button, async (isCurrent) => {
        if (!this.editing || !await confirmAction(
          t("connection.remove_title"), t("connection.remove_detail"), t("connection.remove"), true,
        )) return;
        const value = await invoke<Settings>("remove_profile", { id: this.editing });
        this.editing = value.selected_profile || null;
        this.replaceSettings(value);
        if (!isCurrent()) return;
        this.render();
        required('[name="provider"]', this.content).focus();
        this.setStatus(t("connection.remove_done"));
      });
      return;
    }
    if (action === "clear-search-key") {
      await this.runScoped("search-key", button, async (isCurrent) => {
        const provider = id as SearchProvider;
        const name = searchProviders[provider];
        if (!await confirmAction(
          t("tools.remove_key_title", { provider: name }), t("tools.remove_key_detail"), t("tools.remove_key"), true,
        )) return;
        this.replaceSettings(await invoke<Settings>("save_search_key", { provider, key: null, sessionOnly: false }));
        if (!isCurrent()) return;
        this.renderSearchKey(provider);
        required('[data-form="search-key"] [name="key"]', this.content).focus();
        this.updateSearchRouteDetails();
        this.setStatus(t("tools.remove_key_done", { provider: name }));
      });
      return;
    }
    if (action === "edit-skill" || action === "duplicate-skill") {
      await this.runScoped("skill-open", button, async (isCurrent) => {
        const file = await invoke<SkillFile>("read_skill", { name: id });
        if (!isCurrent()) return;
        const entry = action === "edit-skill" ? file : {
          name: "", revision: null,
          markdown: file.markdown.replace(/^name:[^\r\n]*/m, `name: ${id.slice(0, 56).replace(/-+$/, "")}-copy`),
        };
        this.openSkillEditor(entry);
      });
      return;
    }
    if (action === "import-skill") {
      await this.runScoped("skill-import", button, async (isCurrent) => {
        const markdown = await invoke<string | null>("import_skill");
        if (markdown && isCurrent()) {
          this.openSkillEditor({ name: "", markdown, revision: null });
        }
      });
      return;
    }
    if (action === "toggle-skill") {
      await this.runScoped(`skill-toggle:${id}`, button, async (isCurrent) => {
        const skill = this.skills.find((entry) => entry.name === id);
        if (!skill) return;
        this.replaceSkills(await invoke<Skill[]>("toggle_skill", { name: id, enabled: !skill.enabled }));
        if (!isCurrent()) return;
        this.renderSkillLibraryItems();
        this.content.querySelector<HTMLElement>(`[data-settings="toggle-skill"][data-id="${CSS.escape(id)}"]`)?.focus();
      });
      return;
    }
    if (action === "delete-skill") {
      await this.runScoped(`skill-delete:${id}`, button, async (isCurrent) => {
        if (!await confirmAction(
          t("skill.delete_title", { name: id }), t("skill.delete_detail"), t("skill.delete"), true,
        )) return;
        this.replaceSkills(await invoke<Skill[]>("delete_skill", { name: id }));
        if (!isCurrent()) return;
        this.render();
        const nextFocus = this.content.querySelector<HTMLElement>('[data-settings="edit-skill"]')
          ?? required('[data-settings="new-skill"]', this.content);
        nextFocus.focus();
        this.setStatus(t("skill.deleted", { name: id }));
      });
      return;
    }
    if (action === "export-skill") {
      await this.runScoped(`skill-export:${id}`, button, async () => {
        await invoke("export_skill", { name: id });
      });
      return;
    }
    if (action === "add-reference" && this.skillFile?.name) {
      await this.runScoped("skill-ref-add", button, async (isCurrent) => {
        const name = this.skillFile!.name;
        this.replaceSkills(await invoke<Skill[]>("skill_reference", { name }));
        if (!isCurrent()) return;
        const references = this.skills.find((skill) => skill.name === name)?.references ?? [];
        required("[data-skill-references]", this.content).innerHTML = this.renderSkillReferencesMarkup(references);
      });
      return;
    }
    if (action === "remove-reference" && this.skillFile?.name && id) {
      await this.runScoped(`skill-ref-remove:${id}`, button, async (isCurrent) => {
        const name = this.skillFile!.name;
        if (!await confirmAction(
          t("skill.reference_remove_title"),
          t("skill.reference_remove_detail", { name: id }),
          t("skill.delete"),
          true,
        )) return;
        this.replaceSkills(await invoke<Skill[]>("remove_skill_reference", { name, filename: id }));
        if (!isCurrent()) return;
        const references = this.skills.find((skill) => skill.name === name)?.references ?? [];
        required("[data-skill-references]", this.content).innerHTML = this.renderSkillReferencesMarkup(references);
        this.content.querySelector<HTMLElement>('[data-settings="add-reference"]')?.focus();
        this.setStatus(t("skill.reference_removed", { name: id }));
      });
      return;
    }
    if (action === "use-skill") {
      const skill = this.skills.find((entry) => entry.name === id && entry.enabled);
      if (skill) {
        this.returnFocus = null;
        this.dialog.close();
        this.onSkill(skill);
      }
      return;
    }
    if (action === "update-check") {
      await this.runScoped("update-check", button, async (isCurrent) => {
        const snapshot = await invoke<UpdateSnapshot>("check_for_updates");
        this.updateSnapshot = snapshot;
        this.onUpdateState(snapshot);
        if (isCurrent() && this.tab === "general") this.renderUpdatesSection();
      }, true);
      return;
    }
    if (action === "update-install") {
      await this.runScoped("update-install", button, async (isCurrent) => {
        const snapshot = await invoke<UpdateSnapshot>("install_update");
        this.updateSnapshot = snapshot;
        this.onUpdateState(snapshot);
        if (isCurrent() && this.tab === "general") this.renderUpdatesSection();
      });
      return;
    }
    if (action === "update-cancel") {
      const snapshot = await invoke<UpdateSnapshot>("cancel_update_download");
      this.updateSnapshot = snapshot;
      this.onUpdateState(snapshot);
      if (this.tab === "general") this.renderUpdatesSection();
      return;
    }
    if (action === "update-restart" && id) {
      await this.onRequestRestart(id);
      return;
    }
    if (action === "update-skip" && id) {
      await this.runScoped("update-skip", button, async (isCurrent) => {
        const value = await invoke<Settings>("skip_update_version", { version: id });
        this.replaceSettings(value);
        if (isCurrent()) this.setStatus(t("update.skipped", { version: id }));
      });
      return;
    }
    if (action === "update-open-release") {
      await this.runScoped("update-open", button, async () => {
        await invoke("open_release_page");
      });
      return;
    }
    if (action === "update-copy-cmd") {
      const st = this.updateSnapshot.state;
      const cmd = (st.status === "available" || st.status === "downloading" || st.status === "installing" || st.status === "ready_to_restart")
        ? st.update.manual_command
        : st.status === "error"
          ? st.fallback_update?.manual_command
          : null;
      if (cmd) {
        await this.runScoped("update-copy", button, async (isCurrent) => {
          await invoke("copy_text", { value: cmd });
          if (isCurrent()) this.setStatus(t("update.copied_command"));
        });
      }
      return;
    }
    if (action === "clear-fish-key") {
      await this.runScoped("fish-key", button, async (isCurrent) => {
        if (!await confirmAction(
          t("voice.remove_key_title"), t("voice.remove_key_detail"), t("voice.remove_key"), true,
        )) return;
        this.replaceSettings(await invoke<Settings>("save_fish_audio_key", { key: null, sessionOnly: false }));
        if (!isCurrent()) return;
        this.renderVoice();
        this.setStatus(t("voice.fish_key_removed"));
      });
      return;
    }
    if (action === "test-fish-key") {
      const form = button.form;
      const draftKey = form ? (new FormData(form).get("key")?.toString().trim() || null) : null;
      await this.runScoped("fish-key-test", button, async (isCurrent) => {
        await invoke("test_fish_audio_key", { key: draftKey, clearKey: false });
        if (isCurrent()) this.setStatus(t("voice.fish_key_tested"));
      }, true);
      return;
    }
    if (action === "browse-voices") {
      this.voiceCatalogOpen = !this.voiceCatalogOpen;
      button.setAttribute("aria-expanded", String(this.voiceCatalogOpen));
      const box = this.content.querySelector<HTMLElement>("#voice-catalog");
      if (box) box.hidden = !this.voiceCatalogOpen;
      if (this.voiceCatalogOpen) {
        await this.loadVoiceCatalog(1, false);
        this.content.querySelector<HTMLInputElement>("#voice-catalog-filter")?.focus();
      }
      return;
    }
    if (action === "voice-scope" && (id === "licensed" || id === "community" || id === "mine")) {
      this.voiceCatalogScope = id;
      for (const b of this.content.querySelectorAll<HTMLButtonElement>('[data-settings="voice-scope"]')) {
        b.setAttribute("aria-pressed", String(b.dataset.id === id));
      }
      await this.loadVoiceCatalog(1, false);
      return;
    }
    if (action === "voice-catalog-more") {
      await this.loadVoiceCatalog(this.voiceCatalogPage + 1, true);
      return;
    }
    if (action === "pick-voice" && id) {
      const form = this.content.querySelector<HTMLFormElement>('[data-form="voice"]');
      if (form) {
        const name = button.dataset.name ?? id;
        required<HTMLInputElement>('[name="voice_id"]', form).value = id;
        required<HTMLInputElement>('[name="voice_name"]', form).value = name;
        const label = form.querySelector<HTMLElement>("#voice-selected-label");
        if (label) {
          label.innerHTML = `${escape(name)} · <button type="button" class="inline-link" data-settings="clear-voice-id">${escape(t("voice.voice_clear"))}</button>`;
        }
        this.renderVoiceCatalogItems();
      }
      return;
    }
    if (action === "clear-voice-id") {
      const form = this.content.querySelector<HTMLFormElement>('[data-form="voice"]');
      if (form) {
        required<HTMLInputElement>('[name="voice_id"]', form).value = "";
        required<HTMLInputElement>('[name="voice_name"]', form).value = "";
        const label = form.querySelector<HTMLElement>("#voice-selected-label");
        if (label) label.textContent = t("voice.default_voice");
        this.renderVoiceCatalogItems();
      }
      return;
    }
    if (action === "preview-voice") {
      const form = this.content.querySelector<HTMLFormElement>('[data-form="voice"]');
      if (!form) return;
      const data = new FormData(form);
      const model = String(data.get("tts_model") ?? "s3-pro") as FishTtsModel;
      const voiceId = String(data.get("voice_id") ?? "").trim();
      const speed = Number(data.get("tts_speed") ?? 1.0);
      await this.runScoped("preview-voice", button, async () => {
        await invoke("preview_voice", { model, voiceId, speed });
      }, true);
      return;
    }
    if (action === "toggle-mic-test") {
      if (this.micTestActive) {
        this.stopMicTest();
        return;
      }
      const canvas = this.content.querySelector<HTMLCanvasElement>("#mic-test-canvas");
      const device = this.content.querySelector<HTMLSelectElement>("#voice-input-device")?.value || null;
      if (!canvas) return;
      const channel = new Channel<ArrayBuffer>();
      const viz = new AudioVisualizer(canvas, "meter");
      channel.onmessage = (frame) => viz.pushFrame(frame);
      const gen = ++this.micTestGen;
      await this.runScoped("mic-test", button, async (isCurrent) => {
        const started = await invoke<boolean>("start_mic_test", { device, onLevel: channel });
        if (!started || !isCurrent() || this.micTestGen !== gen) {
          viz.stop();
          if (started) void invoke("stop_mic_test").catch(() => {});
          return;
        }
        this.micTestActive = true;
        this.micVisualizer = viz;
        viz.start();
        button.setAttribute("aria-pressed", "true");
        button.innerHTML = `${icon("square")}<span>${escape(t("voice.mic_test_stop"))}</span>`;
      }, true);
      return;
    }
    if (action === "quit") {
      await this.runScoped("quit", button, async () => {
        if (!this.hasCurrentEdits() || await discardEdits()) await invoke("quit");
      });
    }
  }

  private async onSubmit(form: HTMLFormElement) {
    const data = new FormData(form);
    const field = (name: string) => String(data.get(name) ?? "");
    const submitButton = form.querySelector<HTMLButtonElement>('[type="submit"]');
    const formType = form.dataset.form ?? "form";
    await this.runScoped(`submit:${formType}`, submitButton, async (isCurrent) => {
      if (formType === "profile") {
        const draft = this.connectionDraft(data);
        const settings = await invoke<Settings>("save_profile", draft);
        this.editing = draft.profile.id
          || settings.profiles.find((item) => !this.settings.profiles.some((known) => known.id === item.id))?.id
          || null;
        this.replaceSettings(settings);
        if (!isCurrent()) return;
        this.render();
        required('[data-form="profile"] [type="submit"]', this.content).focus();
        this.setStatus(t("connection.save_done"));
      }
      if (formType === "tools") {
        const id = required<HTMLSelectElement>("#tools-profile", this.content).value;
        const profile = this.settings.profiles.find((item) => item.id === id);
        if (!profile) return;
        const provider = field("search_provider") as SearchProvider | "";
        this.replaceSettings(await invoke<Settings>("save_profile", {
          profile: {
            ...profile,
            tools: {
              web_search: data.has("web_search"),
              read_attachment: data.has("read_attachment"),
              search_provider: provider || null,
            },
          },
          key: null, sessionOnly: false, clearKey: false,
        }));
        if (!isCurrent() || !form.isConnected) return;
        for (const input of form.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')) {
          input.defaultChecked = data.has(input.name);
        }
        for (const option of required<HTMLSelectElement>('[name="search_provider"]', form).options) {
          option.defaultSelected = option.value === provider;
        }
        this.updateSearchRouteDetails();
        this.setStatus(t("tools.saved"));
      }
      if (formType === "search-key") {
        const provider = form.dataset.provider as SearchProvider;
        const name = searchProviders[provider];
        const key = field("key").trim();
        if (!key) throw new Error(t("tools.key_needed", { provider: name }));
        this.replaceSettings(await invoke<Settings>("save_search_key", {
          provider, key, sessionOnly: data.has("session_only"),
        }));
        if (!isCurrent()) return;
        const restoreFocus = form.contains(document.activeElement);
        this.renderSearchKey(provider);
        if (restoreFocus) required('[data-form="search-key"] [type="submit"]', this.content).focus();
        this.updateSearchRouteDetails();
        this.setStatus(t("tools.key_saved", { provider: name }));
      }
      if (formType === "skill") {
        const markdown = this.currentSkillMarkdown();
        this.replaceSkills(await invoke<Skill[]>("save_skill", {
          markdown,
          revision: this.skillFile?.revision ?? null,
        }));
        if (!isCurrent()) return;
        this.skillFile = null;
        this.skillRawFallbackNotice = false;
        this.render();
        required('[data-settings="new-skill"]', this.content).focus();
        this.setStatus(t("skill.saved"));
      }
      if (formType === "fish-key") {
        const key = field("key").trim();
        if (!key) throw new Error(t("voice.key_needed"));
        this.replaceSettings(await invoke<Settings>("save_fish_audio_key", {
          key, sessionOnly: data.has("session_only"),
        }));
        if (!isCurrent()) return;
        this.renderVoice();
        required('[data-form="fish-key"] [type="submit"]', this.content).focus();
        this.setStatus(t("voice.fish_key_saved"));
      }
      if (formType === "voice") {
        const audio: AudioSettings = {
          tts_model: field("tts_model") as FishTtsModel,
          tts_latency: field("tts_latency") as FishLatency,
          voice_id: field("voice_id").trim(),
          voice_name: field("voice_name").trim(),
          tts_speed: Number(field("tts_speed") || "1.0"),
          drama_temperature: Number(field("drama_temperature") || "0.7"),
          drama_top_p: Number(field("drama_top_p") || "0.7"),
          expressive_cues: data.has("expressive_cues"),
          stt_language: field("stt_language").trim() || null,
          dictation_mode: (field("dictation_mode") || "toggle") as DictationMode,
          dictation_shortcut: (field("dictation_shortcut") || "primary_shift_v") as DictationShortcut,
          dictation_silence_ms: Number(field("dictation_silence_ms") || "1800"),
          dictation_sounds: data.has("dictation_sounds"),
          auto_send_dictation: data.has("auto_send_dictation"),
          voice_input_mode: (field("voice_input_mode") || "hands_free") as VoiceInputMode,
          echo_cancellation: data.has("echo_cancellation"),
          barge_in: data.has("barge_in"),
          stop_mic_on_hide: data.has("stop_mic_on_hide"),
          input_device: field("input_device").trim() || null,
          output_device: field("output_device").trim() || null,
        };
        this.replaceSettings(await invoke<Settings>("save_audio_settings", { settings: audio }));
        if (!isCurrent()) return;
        this.renderVoice();
        required('[data-form="voice"] [type="submit"]', this.content).focus();
        this.setStatus(t("voice.saved"));
      }
      if (formType === "shortcut") {
        const shortcut = field("shortcut").trim();
        await invoke("set_shortcut", { shortcut });
        if (!isCurrent() || !form.isConnected) return;
        required<HTMLInputElement>('[name="shortcut"]', form).defaultValue = shortcut;
        this.setStatus(t("general.shortcut_saved"));
      }
    });
  }
}
