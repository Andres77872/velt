import { ipc } from "../ipc/commands";
import { confirmAction, icon, primaryShortcut, required } from "../lib/dom";
import { t } from "../lib/i18n";
import { appState } from "../state/store";
import type { AvailableUpdate, Settings } from "../types";
import { showAppMessage } from "./app_message";
import type { AppMessageAction, AppMessageBlock } from "./app_message";

export function isMacOsManualUpdate(): boolean {
  const snap = appState.updateSnapshot;
  return snap.install_kind === "mac_os_app" && snap.capability === "notify_only";
}

function activeManualUpdate(): AvailableUpdate | null {
  const st = appState.updateSnapshot.state;
  if (st.status === "available") return st.update;
  if (st.status === "error" && st.fallback_update) return st.fallback_update;
  return null;
}

export function renderUpdateChrome() {
  const settingsBtn = required("#settings-button");
  const banner = required("#update-banner");
  const bannerIcon = required("#update-banner-icon");
  const bannerText = required("#update-banner-text");
  const cta = required<HTMLButtonElement>("#update-banner-cta");
  const st = appState.updateSnapshot.state;
  const macManual = isMacOsManualUpdate();

  const readyUpdate = st.status === "ready_to_restart" ? st.update : null;
  const availableUpdate = st.status === "available" && !st.update.skipped ? st.update : null;
  const hasIndicator = Boolean(readyUpdate || availableUpdate);

  settingsBtn.classList.toggle("has-update", hasIndicator);
  settingsBtn.classList.toggle("has-update-warn", Boolean(availableUpdate && macManual));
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
    banner.dataset.tone = "info";
    bannerIcon.innerHTML = icon("download");
    bannerText.textContent = t("update.ready_short", { version: readyUpdate.version });
    cta.textContent = t("update.restart");
    cta.dataset.action = "update-restart";
    cta.dataset.id = readyUpdate.version;
  } else if (availableUpdate) {
    const key = `available:${availableUpdate.version}`;
    banner.hidden = appState.dismissedUpdateKey === key;
    if (macManual) {
      banner.dataset.tone = "warning";
      bannerIcon.innerHTML = icon("triangle-alert");
      bannerText.textContent = t("update.macos_available_short", { version: availableUpdate.version });
      cta.textContent = t("update.how_to_upgrade");
      cta.dataset.action = "update-guide";
      cta.dataset.id = availableUpdate.version;
    } else {
      banner.dataset.tone = "info";
      bannerIcon.innerHTML = icon("download");
      bannerText.textContent = t("update.available_short", { version: availableUpdate.version });
      cta.textContent = t("update.view");
      cta.dataset.action = "update-view";
      cta.dataset.id = availableUpdate.version;
    }
  } else {
    banner.hidden = true;
    delete banner.dataset.tone;
  }
}

export function dismissUpdateBanner() {
  const st = appState.updateSnapshot.state;
  if (st.status === "ready_to_restart") appState.dismissedUpdateKey = `ready:${st.update.version}`;
  else if (st.status === "available") appState.dismissedUpdateKey = `available:${st.update.version}`;
  renderUpdateChrome();
}

export async function showMacOsUpgradeMessage(
  onSettings: (settings: Settings) => void,
  onStatus?: (message: string) => void,
): Promise<boolean> {
  const update = activeManualUpdate();
  if (!update) return false;

  const snap = appState.updateSnapshot;
  const summary = snap.capability_reason?.key === "update.reason_move_to_apps"
    ? t("update.macos_guide_move_summary")
    : t("update.macos_guide_summary");

  const blocks: AppMessageBlock[] = [];
  if (update.manual_command) {
    blocks.push({
      kind: "command",
      heading: t("update.macos_guide_cmd_heading"),
      label: "Terminal",
      command: update.manual_command,
      copyLabel: t("app.copy"),
      onCopy: async (command) => {
        await ipc.copyText(command);
      },
    });
  }
  blocks.push({
    kind: "steps",
    heading: t("update.macos_guide_steps_heading"),
    items: [
      t("update.macos_guide_step_install"),
      t("update.macos_guide_step_relaunch", { version: update.version }),
    ],
  });
  if (update.notes.trim()) {
    blocks.push({
      kind: "details",
      summary: t("update.release_notes", { version: update.version }),
      markdown: update.notes,
    });
  }

  const actions: AppMessageAction[] = [];
  if (!update.skipped) {
    actions.push({
      id: "skip",
      label: t("update.skip", { version: update.version }),
      variant: "quiet",
      closeOnSelect: true,
      onSelect: async () => {
        const value = await ipc.skipUpdateVersion(update.version);
        onSettings(value);
        onStatus?.(t("update.skipped", { version: update.version }));
      },
    });
  }
  actions.push({
    id: "download",
    label: t("update.download_github", { version: update.version }),
    icon: "external-link",
    variant: "primary",
    onSelect: async () => {
      await ipc.openReleasePage();
    },
  });

  await showAppMessage({
    id: "macos-upgrade-guide",
    tone: "warning",
    title: t("update.macos_guide_title", { version: update.version }),
    subtitle: t("update.macos_guide_meta", {
      current: snap.current_version,
      next: update.version,
    }),
    summary,
    blocks,
    actions,
    closeLabel: t("app.close"),
  });
  return true;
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
