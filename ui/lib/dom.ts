import {
  ArrowDown, ArrowUp, ArrowUpRight, AudioLines, BookOpen, Check, ChevronDown, CircleAlert, CircleDot,
  Clipboard, ClipboardPaste, Copy, CornerDownRight, Download, ExternalLink, FileText, Globe, Hand, Image, Info,
  Keyboard, KeyRound, Languages, Lightbulb, LoaderCircle, Maximize2, Mic, MicOff, Minimize2, Monitor, Moon,
  MessagesSquare, Paperclip, Pause, Pencil, Phone, PhoneOff, Pin, Play, Plug, Plus, RefreshCw, RotateCcw, Settings2, Sparkles, Square, Sun, Terminal, Timer,
  Trash2, TriangleAlert, Volume2, VolumeX, X,
  createElement,
} from "lucide";
import { messageText, t } from "./i18n";
import type { Message } from "./i18n";
import type { DictationMode, DictationShortcut, Shortcut } from "../types";

const glyphs = {
  "arrow-down": ArrowDown, "arrow-up": ArrowUp, "arrow-up-right": ArrowUpRight, "audio-lines": AudioLines,
  "book-open": BookOpen, check: Check, "chevron-down": ChevronDown, "circle-alert": CircleAlert,
  "circle-dot": CircleDot, clipboard: Clipboard, "clipboard-paste": ClipboardPaste, copy: Copy,
  "corner-down-right": CornerDownRight, download: Download, "external-link": ExternalLink,
  "file-text": FileText, globe: Globe, hand: Hand, image: Image, info: Info, keyboard: Keyboard, "key-round": KeyRound,
  languages: Languages, lightbulb: Lightbulb, "loader-circle": LoaderCircle, "maximize-2": Maximize2, mic: Mic,
  "mic-off": MicOff, "minimize-2": Minimize2, monitor: Monitor,
  "messages-square": MessagesSquare, phone: Phone, "phone-off": PhoneOff,
  moon: Moon, paperclip: Paperclip, pause: Pause, pencil: Pencil, pin: Pin, play: Play, plug: Plug, plus: Plus, "refresh-cw": RefreshCw,
  "rotate-ccw": RotateCcw, "settings-2": Settings2, sparkles: Sparkles, square: Square, sun: Sun,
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

export type IconName = keyof typeof glyphs;

export function icon(name: IconName): string {
  return iconMarkup[name];
}

/** Both states share one grid cell. The button owns its permanent accessible name. */
export function copyContent(label?: string): string {
  return `<span class="copy-idle" aria-hidden="true">${icon("copy")}${escape(label)}</span>
    <span class="copy-done" aria-hidden="true">${icon("check")}${label ? escape(t("app.copied_short")) : ""}</span>`;
}

export function safeIcon(name: string, fallback: IconName = "terminal"): IconName {
  return Object.hasOwn(glyphs, name) ? (name as IconName) : fallback;
}

export function isMac(): boolean {
  const uaData = (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData;
  const platform = uaData?.platform ?? navigator.platform ?? "";
  return /mac/i.test(platform);
}

export function isWindows(): boolean {
  const uaData = (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData;
  const platform = uaData?.platform ?? navigator.platform ?? "";
  return /win/i.test(platform);
}

export function primaryShortcut(key: string): string {
  return `${isMac() ? "Cmd" : "Ctrl"}+${key}`;
}

export function displayDictationShortcut(shortcut: DictationShortcut): string {
  const mac = isMac();
  switch (shortcut) {
    case "disabled":
      return t("voice.shortcut_off");
    case "primary_shift_space":
      return `${mac ? "Cmd" : "Ctrl"}+${t("key.shift")}+${t("key.space")}`;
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
  const win = isWindows();
  const names: Record<string, string> = {
    control: "Ctrl", ctrl: "Ctrl", alt: mac ? "Option" : "Alt", option: "Option",
    shift: t("key.shift"), super: mac ? "Cmd" : win ? "Win" : "Super", command: "Cmd", cmd: "Cmd",
    primary: mac ? "Cmd" : "Ctrl", commandorcontrol: mac ? "Cmd" : "Ctrl", space: t("key.space"),
  };
  return keys.map((key) => names[key.trim().toLowerCase()] ?? key.trim()).join(" + ");
}

const chordModifiers: Record<string, string> = {
  control: "ctrl", ctrl: "ctrl", alt: "alt", option: "alt", shift: "shift",
  super: "meta", meta: "meta", logo: "meta", cmd: "meta", command: "meta",
};
const primaryModifiers = new Set(["primary", "commandorcontrol", "commandorctrl", "cmdorctrl", "cmdorcontrol"]);
const chordKeyAliases: Record<string, string> = {
  return: "enter",
  page_up: "pageup",
  page_down: "pagedown",
  up: "arrowup",
  down: "arrowdown",
  left: "arrowleft",
  right: "arrowright",
  apostrophe: "quote",
  grave: "backquote",
};

/**
 * A shortcut as `ctrl+alt+shift+meta+key`, modifiers in that order, so spellings of one chord compare
 * equal: `Ctrl+Shift+Space`, `Control+Shift+KeyV`, the portal's `CTRL+SHIFT+space` or GTK's
 * `<Control><Shift>space`. Null when the text is not a chord.
 */
export function shortcutChord(description: string): string | null {
  const gtk = description.match(/((?:<[\w-]+>)+)([\w-]+)$/u);
  const parts = gtk ? [...(gtk[1].match(/[\w-]+/g) ?? []), gtk[2]] : description.split("+").map((part) => part.trim());
  if (parts.some((part) => !/^[\w-]+$/u.test(part))) return null;
  const rawKey = parts.pop()?.toLowerCase().replace(/^(?:key|digit)(\w)$/u, "$1");
  const key = rawKey ? (chordKeyAliases[rawKey] ?? rawKey) : undefined;
  if (!key || Object.hasOwn(chordModifiers, key) || primaryModifiers.has(key)) return null;
  const mods = new Set<string>();
  for (const part of parts) {
    const name = part.toLowerCase();
    const mod = primaryModifiers.has(name) ? (isMac() ? "meta" : "ctrl") : chordModifiers[name];
    if (!mod) return null;
    mods.add(mod);
  }
  return [...["ctrl", "alt", "shift", "meta"].filter((mod) => mods.has(mod)), key].join("+");
}

/** Whether a keyboard event matches the active global shortcut (effective binding, or requested fallback). */
export function matchesGlobalShortcut(event: KeyboardEvent, global: Shortcut): boolean {
  const { chord } = captureShortcut(event);
  const pressed = chord ? shortcutChord(chord) : null;
  if (!pressed) return false;
  const effective = global.effective ? shortcutChord(global.effective) : null;
  const bound = effective ?? shortcutChord(global.requested);
  return bound !== null && pressed === bound;
}

/** The chord a dictation shortcut is pressed with, as `shortcutChord` writes it. Null for a lone modifier key. */
function dictationChord(shortcut: DictationShortcut): string | null {
  const primary = isMac() ? "Cmd" : "Ctrl";
  switch (shortcut) {
    case "disabled":
      return null;
    case "primary_shift_space":
      return shortcutChord(`${primary}+Shift+Space`);
    case "primary_shift_v":
      return shortcutChord(`${primary}+Shift+V`);
    case "ctrl_space":
      return shortcutChord("Ctrl+Space");
    case "alt_space":
      return shortcutChord("Alt+Space");
    case "f8":
      return shortcutChord("F8");
    case "right_ctrl":
      return null;
  }
}

/**
 * The global shortcut, when it is the same chord as the dictation shortcut. The desktop takes a global
 * shortcut before the panel sees the key, so that dictation shortcut never fires. Compares the
 * binding the desktop reports, or the requested one when there is none or it can't be read.
 */
export function dictationShortcutConflict(dictation: DictationShortcut, global: Shortcut): string | null {
  const chord = dictationChord(dictation);
  if (!chord) return null;
  for (const binding of [global, global.call]) {
    const bound = binding.effective && shortcutChord(binding.effective) ? binding.effective : binding.requested;
    if (shortcutChord(bound) === chord) return bound;
  }
  return null;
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

/** Renders a key sequence as keycaps; every key is escaped. */
export function keycaps(keys: string[]): string {
  return `<span class="keys">${keys.map((key) => `<kbd>${escape(key)}</kbd>`).join("")}</span>`;
}

let beforeModal: (() => Promise<void>) | undefined;

/** Registers work that must finish before any modal dialog opens (the launcher grows to the panel size). */
export function setBeforeModal(hook: () => Promise<void>) {
  beforeModal = hook;
}

export async function prepareModal() {
  await beforeModal?.().catch(() => {});
}

let confirmationId = 0;

export async function confirmAction(
  title: string,
  detail: string,
  action: string,
  danger = false,
): Promise<boolean> {
  return (await chooseAction(title, detail, action, { danger })) === "confirm";
}

export async function chooseAction(
  title: string,
  detail: string,
  action: string,
  options: { danger?: boolean; cancel?: string; discard?: string },
): Promise<"cancel" | "confirm" | "discard"> {
  const trigger = document.activeElement;
  await prepareModal();
  const uid = ++confirmationId;
  const dialog = document.createElement("dialog");
  dialog.className = "confirmation";
  // Keep native dialog semantics. Orca moves focus back to the container for an alertdialog.
  if (options.discard) dialog.classList.add("unsaved");
  dialog.setAttribute("aria-labelledby", `confirmation-title-${uid}`);
  dialog.setAttribute("aria-describedby", `confirmation-detail-${uid}`);
  dialog.innerHTML = `
    <form method="dialog" class="stack">
      <div class="dialog-review">
        <h2 id="confirmation-title-${uid}">${escape(title)}</h2>
        <p id="confirmation-detail-${uid}">${escape(detail)}</p>
      </div>
      <div class="form-actions">
        <button value="cancel" class="quiet" autofocus>${escape(options.cancel ?? t("app.cancel"))}</button>
        <button value="confirm" class="${options.danger ? "primary danger-solid" : "primary"}">${escape(action)}</button>
        ${options.discard ? `<button value="discard" class="quiet danger">${escape(options.discard)}</button>` : ""}
      </div>
    </form>`;
  document.body.append(dialog);
  return new Promise((resolve) => {
    const review = required(".dialog-review", dialog);
    const resize = new ResizeObserver(() => {
      review.tabIndex = review.scrollHeight > review.clientHeight ? 0 : -1;
    });
    resize.observe(review);
    dialog.addEventListener("close", () => {
      resize.disconnect();
      const choice = dialog.returnValue;
      dialog.remove();
      if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus();
      resolve(choice === "confirm" || choice === "discard" ? choice : "cancel");
    }, { once: true });
    dialog.showModal();
  });
}
