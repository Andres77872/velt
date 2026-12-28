import { t } from "../lib/i18n";
import type { TextKey } from "../lib/i18n";
import { searchProviders } from "../types";
import type { KeyState, PromptCommand, Provider, SearchProvider, Settings, Skill, UpdateSnapshot } from "../types";

export type SettingsTab = "connections" | "commands" | "skills" | "tools" | "voice" | "general";

export const providers = ["open_ai", "anthropic", "open_router", "compatible"] as const;

const providerNames = {
  open_ai: "OpenAI",
  anthropic: "Anthropic",
  open_router: "OpenRouter",
};

export function providerName(provider: Provider): string {
  return provider === "compatible" ? t("connection.compatible") : providerNames[provider];
}

export function searchOptions(selected?: SearchProvider | null): string {
  return Object.entries(searchProviders).map(([id, name]) =>
    `<option value="${id}" ${id === selected ? "selected" : ""}>${name}</option>`).join("");
}

export const keyNames: Record<KeyState, TextKey> = {
  saved: "connection.key_saved",
  session: "connection.key_session",
  missing: "connection.key_missing",
};

export function hasEdits(root: ParentNode): boolean {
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
    // WebKit normalizes a range's value ("1") but keeps the authored default ("1.00").
    if (field instanceof HTMLInputElement && field.type === "range") {
      return field.valueAsNumber !== Number(field.defaultValue);
    }
    return field.value !== field.defaultValue;
  });
}

export interface SettingsCallbacks {
  onSettings: (value: Settings) => void;
  onSkills: (value: Skill[]) => void;
  onSkill: (skill: Skill) => void;
  onCommands: (value: PromptCommand[]) => void;
  onCommand: (command: PromptCommand) => void;
  onUpdateState: (snapshot: UpdateSnapshot) => void;
  onRequestRestart: (version: string) => Promise<void>;
  onShowUpdateGuide: (onStatus?: (message: string) => void) => Promise<void>;
}

export interface SettingsContext {
  dialog: HTMLDialogElement;
  content: HTMLDivElement;
  getTab(): SettingsTab;
  getRenderGeneration(): number;
  hasActiveTask(scope: string): boolean;
  confirmLeave(form?: HTMLFormElement): Promise<boolean>;
  setStatus(text?: string, isError?: boolean): void;
  runScoped(
    scope: string,
    trigger: HTMLElement | null,
    operation: (isCurrent: () => boolean) => Promise<void>,
    keepFocus?: boolean,
  ): Promise<void>;
  render(): void;
  close(): Promise<void>;
  closeForSkill(skill: Skill): void;
  closeForCommand(command: PromptCommand): void;
  replaceSettings(value: Settings): void;
  replaceSkills(value: Skill[]): void;
  replaceCommands(value: PromptCommand[]): void;
  notifyUpdateState(snapshot: UpdateSnapshot): void;
  requestRestart(version: string): Promise<void>;
  showUpdateGuide(): Promise<void>;
}
