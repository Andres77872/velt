import { errorKey, errorText, escape, icon, required } from "../lib/dom";
import { t } from "../lib/i18n";
import type { TextKey } from "../lib/i18n";
import { VOICE_ERROR_KEYS } from "../state/store";

let statusTimer = 0;
let lastAnnouncement = "";
const copyTimers = new WeakMap<HTMLElement, number>();

/** The fix an error offers in place, by the action its button runs. */
const alertActions = {
  "open-voice-settings": "voice.settings_open",
  "enable-vision": "app.enable_vision",
} as const satisfies Record<string, TextKey>;

export function setStatus(message = "", error = false, action?: keyof typeof alertActions) {
  window.clearTimeout(statusTimer);
  const banner = required("#panel-status");
  const alertBox = required("#panel-alert");
  const alertText = required("#panel-alert-text");
  const alertAction = required("#panel-alert-action");
  if (!message) {
    banner.textContent = "";
    alertText.textContent = "";
    alertAction.hidden = true;
    alertBox.hidden = true;
    return;
  }
  if (error) {
    banner.textContent = "";
    alertText.textContent = message;
    if (action) {
      alertAction.dataset.action = action;
      alertAction.textContent = t(alertActions[action]);
    }
    alertAction.hidden = !action;
    alertBox.hidden = false;
  } else {
    alertText.textContent = "";
    alertAction.hidden = true;
    alertBox.hidden = true;
    banner.textContent = message;
    statusTimer = window.setTimeout(() => {
      if (banner.textContent === message) banner.textContent = "";
    }, 3500);
  }
}

export function announce(text: string) {
  if (text === lastAnnouncement) return;
  lastAnnouncement = text;
  required("#answer-updates").textContent = text;
}

export function resetAnnouncement() {
  lastAnnouncement = "";
  required("#answer-updates").textContent = "";
}

export async function task(action: () => Promise<void>) {
  try {
    setStatus();
    await action();
  } catch (error) {
    const key = errorKey(error);
    setStatus(errorText(error), true, VOICE_ERROR_KEYS.has(key)
      ? "open-voice-settings"
      : key === "error.vision_required" ? "enable-vision" : undefined);
  }
}

export function flashCopied(button: HTMLElement) {
  const existing = copyTimers.get(button);
  if (existing) window.clearTimeout(existing);
  const label = button.querySelector("span");
  const originalIcon = icon("copy");
  const originalText = label?.textContent ?? t("app.copy");
  button.dataset.copied = "true";
  button.innerHTML = `${icon("check")}<span>${escape(t("app.copied_short"))}</span>`;
  announce(t("app.copied"));
  const timer = window.setTimeout(() => {
    copyTimers.delete(button);
    if (!button.isConnected) return;
    delete button.dataset.copied;
    button.innerHTML = `${originalIcon}<span>${escape(originalText)}</span>`;
  }, 1600);
  copyTimers.set(button, timer);
}
