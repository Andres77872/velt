import { errorKey, errorText, escape, icon, required } from "../lib/dom";
import { t } from "../lib/i18n";
import { VOICE_ERROR_KEYS } from "../state/store";

let statusTimer = 0;
let lastAnnouncement = "";
const copyTimers = new WeakMap<HTMLElement, number>();

export function setStatus(message = "", error = false, openVoiceSettings = false) {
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
    alertAction.hidden = !openVoiceSettings;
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
    setStatus(errorText(error), true, VOICE_ERROR_KEYS.has(key));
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
