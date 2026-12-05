import {
  ArrowDown, ArrowUp, AudioLines, BookOpen, Check, ChevronDown, CircleAlert, CircleDot,
  Clipboard, Copy, Download, ExternalLink, FileText, Globe, Hand, Image, Keyboard, LoaderCircle,
  Maximize2, Mic, MicOff, Paperclip, Pause, Play, Plus, RefreshCw, RotateCcw, Settings2,
  Sparkles, Square, Terminal, Timer, Trash2, TriangleAlert, Volume2, VolumeX, X,
  createElement,
} from "lucide";
import { messageText, t } from "./i18n";
import type { Message } from "./i18n";
import type { DictationMode, DictationShortcut } from "../types";

const glyphs = {
  "arrow-down": ArrowDown, "arrow-up": ArrowUp, "audio-lines": AudioLines, "book-open": BookOpen,
  check: Check, "chevron-down": ChevronDown, "circle-alert": CircleAlert, "circle-dot": CircleDot,
  clipboard: Clipboard, copy: Copy, download: Download, "external-link": ExternalLink,
  "file-text": FileText, globe: Globe, hand: Hand, image: Image, keyboard: Keyboard,
  "loader-circle": LoaderCircle, "maximize-2": Maximize2, mic: Mic, "mic-off": MicOff,
  paperclip: Paperclip, pause: Pause, play: Play, plus: Plus, "refresh-cw": RefreshCw,
  "rotate-ccw": RotateCcw, "settings-2": Settings2, sparkles: Sparkles, square: Square,
  terminal: Terminal, timer: Timer, "trash-2": Trash2, "triangle-alert": TriangleAlert,
  "volume-2": Volume2, "volume-x": VolumeX, x: X,
};
const iconMarkup = Object.fromEntries(Object.entries(glyphs).map(([name, glyph]) => {
  const svg = createElement(glyph);
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");
  svg.setAttribute("stroke-width", "1.75");
  return [name, svg.outerHTML];
}));

export function icon(name: keyof typeof glyphs): string {
  return iconMarkup[name];
}

export function isMac(): boolean {
  const uaData = (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData;
  const platform = uaData?.platform ?? navigator.platform ?? "";
  return /mac/i.test(platform);
}

export function primaryShortcut(key: string): string {
  return `${isMac() ? "Cmd" : "Ctrl"}+${key}`;
}

export function displayDictationShortcut(shortcut: DictationShortcut): string {
  const mac = isMac();
  switch (shortcut) {
    case "primary_shift_v":
      return `${mac ? "Cmd" : "Ctrl"}+${t("key.shift")}+V`;
    case "ctrl_space":
      return `Ctrl+${t("key.space")}`;
    case "alt_space":
      return `${mac ? "Option" : "Alt"}+${t("key.space")}`;
    case "right_ctrl":
      return t("voice.shortcut_right_ctrl_short");
    case "f8":
      return "F8";
  }
}

export function dictationModeLabel(mode: DictationMode): string {
  switch (mode) {
    case "toggle":
      return t("voice.dictation_mode_toggle");
    case "push_to_talk":
      return t("voice.dictation_mode_ptt");
    case "hybrid":
      return t("voice.dictation_mode_hybrid");
    case "auto_stop":
      return t("voice.dictation_mode_auto");
  }
}

export function dictationModeIcon(mode: DictationMode): keyof typeof glyphs {
  switch (mode) {
    case "toggle":
      return "circle-dot";
    case "push_to_talk":
      return "hand";
    case "hybrid":
      return "sparkles";
    case "auto_stop":
      return "timer";
  }
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function displayShortcut(description: string) {
  const gtk = description.match(/((?:<[\w-]+>)+)([\w-]+)$/u);
  const keys = gtk ? [...(gtk[1].match(/[\w-]+/g) ?? []), gtk[2]] : description.split("+");
  if (keys.length < 2 || keys.some((key) => !/^[\w-]+$/u.test(key.trim()))) return description;
  const mac = isMac();
  const names: Record<string, string> = {
    control: "Ctrl", ctrl: "Ctrl", alt: mac ? "Option" : "Alt", option: "Option",
    shift: t("key.shift"), super: mac ? "Cmd" : "Super", command: "Cmd", cmd: "Cmd",
    primary: mac ? "Cmd" : "Ctrl", commandorcontrol: mac ? "Cmd" : "Ctrl", space: t("key.space"),
  };
  return keys.map((key) => names[key.trim().toLowerCase()] ?? key.trim()).join(" + ");
}

export const MODIFIER_CODES = new Set([
  "ControlLeft", "ControlRight", "AltLeft", "AltRight",
  "ShiftLeft", "ShiftRight", "MetaLeft", "MetaRight",
]);

const specialKeyCodes: Record<string, string> = {
  Space: "Space", Tab: "Tab", Enter: "Enter", Backspace: "Backspace", Delete: "Delete",
  Home: "Home", End: "End", PageUp: "PageUp", PageDown: "PageDown",
  ArrowUp: "ArrowUp", ArrowDown: "ArrowDown", ArrowLeft: "ArrowLeft", ArrowRight: "ArrowRight",
  Minus: "Minus", Equal: "Equal", BracketLeft: "BracketLeft", BracketRight: "BracketRight",
  Backslash: "Backslash", Semicolon: "Semicolon", Quote: "Quote",
  Comma: "Comma", Period: "Period", Slash: "Slash", Backquote: "Backquote",
};

export function captureShortcut(event: KeyboardEvent): {
  chord?: string;
  modifiersOnly?: boolean;
  needsModifier?: boolean;
} {
  if (MODIFIER_CODES.has(event.code)) return { modifiersOnly: true };
  let key: string | null = null;
  if (/^Key([A-Z])$/.test(event.code)) key = event.code.slice(3);
  else if (/^Digit([0-9])$/.test(event.code)) key = event.code.slice(5);
  else if (/^F([1-9]|1[0-2])$/.test(event.code)) key = event.code;
  else if (Object.hasOwn(specialKeyCodes, event.code)) key = specialKeyCodes[event.code];
  if (!key) return {};

  const mac = isMac();
  const mods: string[] = [];
  if (event.ctrlKey) mods.push(mac ? "Control" : "Ctrl");
  if (event.altKey) mods.push(mac ? "Option" : "Alt");
  if (event.shiftKey) mods.push("Shift");
  if (event.metaKey) mods.push(mac ? "Cmd" : "Super");
  if (!mods.length) return { needsModifier: true };
  return { chord: [...mods, key].join("+") };
}

export function escape(value: unknown) {
  return String(value ?? "").replace(/[&<>"']/g, (char) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  })[char]!);
}

export function required<T extends HTMLElement>(selector: string, root: ParentNode = document): T {
  const node = root.querySelector<T>(selector);
  if (!node) throw new Error(`Missing required element ${selector}`);
  return node;
}

export function errorKey(error: unknown): string {
  return error && typeof error === "object" && "key" in error
    ? String((error as { key?: unknown }).key)
    : "";
}

export function errorText(error: unknown) {
  if (error && typeof error === "object" && "key" in error && typeof error.key === "string") {
    return messageText(error as Message);
  }
  return error instanceof Error ? error.message : t("app.operation_failed");
}

let confirmationId = 0;

export function confirmAction(
  title: string,
  detail: string,
  action: string,
  danger = false,
): Promise<boolean> {
  const trigger = document.activeElement;
  const uid = ++confirmationId;
  const dialog = document.createElement("dialog");
  dialog.className = "confirmation";
  dialog.setAttribute("aria-labelledby", `confirmation-title-${uid}`);
  dialog.setAttribute("aria-describedby", `confirmation-detail-${uid}`);
  dialog.innerHTML = `
    <form method="dialog" class="stack">
      <h2 id="confirmation-title-${uid}">${escape(title)}</h2>
      <p id="confirmation-detail-${uid}">${escape(detail)}</p>
      <div class="form-actions">
        <button value="cancel" class="quiet" autofocus>${t("app.cancel")}</button>
        <button value="confirm" class="${danger ? "primary danger-solid" : "primary"}">${escape(action)}</button>
      </div>
    </form>`;
  document.body.append(dialog);
  return new Promise((resolve) => {
    dialog.addEventListener("close", () => {
      const accepted = dialog.returnValue === "confirm";
      dialog.remove();
      if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus();
      resolve(accepted);
    }, { once: true });
    dialog.showModal();
  });
}
