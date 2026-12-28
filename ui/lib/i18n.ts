import en from "../../locales/en.json";
import es from "../../locales/es.json";

export type Language = "en" | "es";
export type TextKey = keyof typeof en;
type Arguments = Record<string, string | number>;

export interface Message {
  key: string;
  args?: Arguments;
}

const catalogs: Record<Language, Record<TextKey, string>> = { en, es };
let current: Language = "en";

export function setLanguage(language: Language) {
  current = language;
  document.documentElement.lang = language;
}

export function t(key: TextKey, args: Arguments = {}): string {
  return catalogs[current][key].replace(/\{([a-z_]+)\}/g, (token, name: string) =>
    Object.hasOwn(args, name) ? String(args[name]) : token);
}

/** A whole number written the way the interface language writes it. */
export function formatCount(value: number): string {
  return value.toLocaleString(current);
}

/** Localize display labels only. Numeric input values keep their HTML syntax. */
export function formatDecimal(value: number, digits = 1): string {
  return value.toLocaleString(current, { minimumFractionDigits: digits, maximumFractionDigits: digits });
}

function isTextKey(key: string): key is TextKey {
  return Object.hasOwn(en, key);
}

export function messageText(message: Message): string {
  return isTextKey(message.key) ? t(message.key, message.args) : t("app.operation_failed");
}

export function localizeMarkup(root: ParentNode) {
  const attributes = [
    ["data-text", "textContent"],
    ["data-label", "aria-label"],
    ["data-title", "title"],
    ["data-placeholder", "placeholder"],
  ] as const;
  for (const [data, target] of attributes) {
    for (const element of root.querySelectorAll<HTMLElement>(`[${data}]`)) {
      const key = element.getAttribute(data);
      if (!key || !isTextKey(key)) continue;
      if (target === "textContent") element.textContent = t(key);
      else element.setAttribute(target, t(key));
    }
  }
}
