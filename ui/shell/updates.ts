import { ipc } from "../ipc/commands";
import { confirmAction, primaryShortcut, required } from "../lib/dom";
import { t } from "../lib/i18n";
import { appState } from "../state/store";

export function renderUpdateChrome() {
  const settingsBtn = required("#settings-button");
  const banner = required("#update-banner");
  const bannerText = required("#update-banner-text");
  const cta = required<HTMLButtonElement>("#update-banner-cta");
  const st = appState.updateSnapshot.state;

  const readyUpdate = st.status === "ready_to_restart" ? st.update : null;
  const availableUpdate = st.status === "available" && !st.update.skipped ? st.update : null;
  const hasIndicator = Boolean(readyUpdate || availableUpdate);

  settingsBtn.classList.toggle("has-update", hasIndicator);
  const baseHint = t("app.settings_hint", { shortcut: primaryShortcut(",") });
  if (hasIndicator) {
    settingsBtn.setAttribute("aria-label", t("update.settings_badge"));
    settingsBtn.title = `${baseHint} · ${t("update.settings_badge")}`;
  } else {
    settingsBtn.setAttribute("aria-label", t("app.settings"));
    settingsBtn.title = baseHint;
  }

  if (readyUpdate) {
    const key = `ready:${readyUpdate.version}`;
    banner.hidden = appState.dismissedUpdateKey === key;
    bannerText.textContent = t("update.ready_short", { version: readyUpdate.version });
    cta.textContent = t("update.restart");
    cta.dataset.action = "update-restart";
    cta.dataset.id = readyUpdate.version;
  } else if (availableUpdate) {
    const key = `available:${availableUpdate.version}`;
    banner.hidden = appState.dismissedUpdateKey === key;
    bannerText.textContent = t("update.available_short", { version: availableUpdate.version });
    cta.textContent = t("update.view");
    cta.dataset.action = "update-view";
    cta.dataset.id = availableUpdate.version;
  } else {
    banner.hidden = true;
  }
}

export function dismissUpdateBanner() {
  const st = appState.updateSnapshot.state;
  if (st.status === "ready_to_restart") appState.dismissedUpdateKey = `ready:${st.update.version}`;
  else if (st.status === "available") appState.dismissedUpdateKey = `available:${st.update.version}`;
  renderUpdateChrome();
}

export async function confirmRestartForUpdate(version: string, question: HTMLTextAreaElement) {
  const { session, settings, voice } = appState;
  const isStreaming = Boolean(session.active_id) || voice.mode !== "idle";
  const hasSessionKeys = settings.profiles.some((p) => p.key_state === "session")
    || Object.values(settings.search_key_states).some((s) => s === "session")
    || settings.fish_audio_key_state === "session";
  const hasWork = isStreaming
    || session.turns.length > 0
    || session.draft.trim().length > 0
    || question.value.trim().length > 0
    || session.attachments.length > 0
    || hasSessionKeys;

  if (hasWork) {
    const title = isStreaming
      ? t("update.restart_stream_title")
      : t("update.restart_title", { version });
    const detail = hasSessionKeys
      ? t("update.restart_keys_detail")
      : t("update.restart_session_detail");
    if (!await confirmAction(title, detail, t("update.restart"))) return;
  }
  await ipc.restartForUpdate();
}
