import { ipc } from "../../ipc/commands";
import { captureShortcut, displayShortcut, escape, formatBytes, icon, isMac, required } from "../../lib/dom";
import { messageText, t } from "../../lib/i18n";
import type { Language, TextKey } from "../../lib/i18n";
import { renderSanitizedNotes } from "../../lib/markdown";
import { isManualUpgradeWarning } from "../../shell/updates";
import { appState } from "../../state/store";
import type { Appearance, AvailableUpdate, InstallKind, ShortcutBinding, TextSize } from "../../types";
import type { SettingsContext } from "../context";

const appearances: Array<{ id: Appearance; key: TextKey; glyph: Parameters<typeof icon>[0] }> = [
  { id: "system", key: "general.appearance_system", glyph: "monitor" },
  { id: "light", key: "general.appearance_light", glyph: "sun" },
  { id: "dark", key: "general.appearance_dark", glyph: "moon" },
];

const installKindKeys: Record<InstallKind, TextKey> = {
  linux_app_image: "update.install_appimage",
  linux_deb: "update.install_deb",
  linux_quick_install: "update.install_quick",
  linux_portable: "update.install_portable",
  mac_os_app: "update.install_macos",
  windows_nsis: "update.install_windows_nsis",
  windows_quick_install: "update.install_windows_quick",
  windows_portable: "update.install_windows_portable",
  development: "update.install_dev",
  other: "update.install_other",
};

export class GeneralTab {
  private recordingShortcut: HTMLButtonElement | null = null;

  constructor(private ctx: SettingsContext) {}

  isRecordingShortcut(): boolean {
    return Boolean(this.recordingShortcut);
  }

  stopRecordingShortcut(restoreFocus: boolean) {
    if (!this.recordingShortcut) return;
    const button = this.recordingShortcut;
    this.recordingShortcut = null;
    button.setAttribute("aria-pressed", "false");
    button.innerHTML = `${icon("keyboard")}<span>${escape(t("general.shortcut_record"))}</span>`;
    if (restoreFocus) button.focus();
  }

  private shortcutText(binding: ShortcutBinding = appState.shortcut): string {
    const detail = messageText(binding.detail);
    return binding.effective ? `${displayShortcut(binding.effective)} · ${detail}` : detail;
  }

  updateShortcutDisplay() {
    if (this.ctx.dialog.open && this.ctx.getTab() === "general") {
      const status = this.ctx.content.querySelector("#current-shortcut");
      if (status) status.textContent = this.shortcutText();
      const call = this.ctx.content.querySelector("#current-call-shortcut");
      if (call) call.textContent = this.shortcutText(appState.shortcut.call);
    }
  }

  render(shortcut = appState.shortcut.requested, call = appState.shortcut.call.requested) {
    const placeholder = isMac() ? "Control+Shift+Space" : "Ctrl+Shift+Space";
    this.ctx.content.innerHTML = `
      <div class="stack general-settings">
        <section class="stack compact">
          <h2>${escape(t("general.interface"))}</h2>
          <p class="muted">${escape(t("settings.apply_now"))}</p>
          <label>${escape(t("general.language"))}
            <select id="interface-language">
              <option value="en" lang="en">${escape(t("language.english"))}</option>
              <option value="es" lang="es">${escape(t("language.spanish"))}</option>
            </select>
          </label>
          <div class="appearance-row">
            <span id="appearance-label">${escape(t("general.appearance"))}</span>
            <div class="mode-toggle" role="group" aria-labelledby="appearance-label">${appearances.map((item) =>
              `<button type="button" data-settings="appearance" data-id="${item.id}" aria-pressed="${(appState.settings.appearance ?? "system") === item.id}">${icon(item.glyph)}<span>${escape(t(item.key))}</span></button>`).join("")}</div>
          </div>
          <div class="field-pair text-size">
            <label>${escape(t("general.text_size"))}
              <select id="text-size">
                ${(["standard", "large", "larger"] as const).map((size) =>
                  `<option value="${size}"${size === appState.settings.text_size ? " selected" : ""}>${escape(t(`general.size_${size}`))}</option>`).join("")}
              </select>
            </label>
            <button type="button" class="quiet" data-settings="reset-text">${escape(t("general.text_reset"))}</button>
          </div>
          <p class="text-preview">${escape(t("general.size_example"))}</p>
        </section>
        <section class="stack compact">
          <h2>${escape(t("general.answers"))}</h2>
          <div class="switch-row">
            <label class="check"><input type="checkbox" role="switch" id="hold-answer" aria-describedby="hold-answer-detail" ${appState.settings.hold_answer_start ? "checked" : ""}> ${escape(t("general.hold_answer"))}</label>
            <p id="hold-answer-detail" class="muted">${escape(t("general.hold_answer_detail"))}</p>
          </div>
          <div class="switch-row">
            <label class="check"><input type="checkbox" role="switch" id="notify-hidden" aria-describedby="notify-detail" ${appState.settings.notify_when_hidden ? "checked" : ""}> ${escape(t("general.notify_hidden"))}</label>
            <p id="notify-detail" class="muted">${escape(t("general.notify_detail"))}</p>
          </div>
          <div class="switch-row">
            <label class="check"><input type="checkbox" role="switch" id="follow-ups" aria-describedby="follow-ups-detail" ${appState.settings.follow_ups ? "checked" : ""}> ${escape(t("general.follow_ups"))}</label>
            <p id="follow-ups-detail" class="muted">${escape(t("general.follow_ups_detail"))}</p>
          </div>
          <div class="switch-row">
            <label class="check"><input type="checkbox" role="switch" id="always-on-top" aria-describedby="always-on-top-detail" ${appState.settings.always_on_top ? "checked" : ""}> ${escape(t("general.always_on_top"))}</label>
            <p id="always-on-top-detail" class="muted">${escape(t("general.always_on_top_detail"))}</p>
          </div>
          <div class="switch-row">
            <label class="check"><input type="checkbox" role="switch" id="hide-on-blur" aria-describedby="hide-on-blur-detail" ${appState.settings.hide_on_blur ? "checked" : ""}> ${escape(t("general.hide_on_blur"))}</label>
            <p id="hide-on-blur-detail" class="muted">${escape(t("general.hide_on_blur_detail"))}</p>
          </div>
        </section>
        <form data-form="shortcut" class="stack general-section">
          <h2>${escape(t("general.shortcuts"))}</h2>
          <div class="shortcut-field">
            <label><span id="text-shortcut-label">${escape(t("general.shortcut"))}</span>
              <input name="shortcut" required value="${escape(appState.shortcut.requested)}" placeholder="${placeholder}">
            </label>
            <button type="button" class="secondary" data-settings="record-shortcut" aria-pressed="false" aria-describedby="text-shortcut-label">${icon("keyboard")}<span>${escape(t("general.shortcut_record"))}</span></button>
          </div>
          <p id="current-shortcut" class="muted" role="status">${escape(this.shortcutText())}</p>
          <div class="shortcut-field">
            <label><span id="call-shortcut-label">${escape(t("general.call_shortcut"))}</span>
              <input name="call_shortcut" value="${escape(appState.shortcut.call.requested)}" aria-describedby="call-shortcut-note">
            </label>
            <button type="button" class="secondary" data-settings="record-shortcut" aria-pressed="false" aria-describedby="call-shortcut-label">${icon("keyboard")}<span>${escape(t("general.shortcut_record"))}</span></button>
          </div>
          <p id="call-shortcut-note" class="muted">${escape(t("general.call_shortcut_detail"))}</p>
          <p id="current-call-shortcut" class="muted" role="status">${escape(this.shortcutText(appState.shortcut.call))}</p>
          <div class="form-actions"><button class="primary" type="submit">${escape(t("general.shortcut_save"))}</button></div>
        </form>
        <section id="updates-section" class="stack compact general-section"></section>
        <section class="stack compact general-section general-danger">
          <h2>${escape(t("general.application"))}</h2>
          <p class="muted">${escape(t("general.quit_detail"))}</p>
          <div class="form-actions"><button class="quiet danger" type="button" data-settings="quit">${escape(t("native.quit"))}</button></div>
        </section>
      </div>`;
    required<HTMLSelectElement>("#interface-language", this.ctx.content).value = appState.settings.language;
    required<HTMLInputElement>('[name="shortcut"]', this.ctx.content).value = shortcut;
    required<HTMLInputElement>('[name="call_shortcut"]', this.ctx.content).value = call;
    this.renderUpdatesSection();
  }

  renderUpdatesSection() {
    const section = this.ctx.content.querySelector<HTMLElement>("#updates-section");
    if (!section) return;
    const focusedAction = document.activeElement instanceof HTMLElement && section.contains(document.activeElement)
      ? (document.activeElement.dataset.settings ?? document.activeElement.id)
      : null;
    const notesWasOpen = Boolean(section.querySelector<HTMLDetailsElement>(".release-notes")?.open);
    const snap = appState.updateSnapshot;
    const isManualWarn = isManualUpgradeWarning();
    const installLabel = t(installKindKeys[snap.install_kind]);
    const meta = t("update.version_meta", { version: snap.current_version, install: installLabel });
    const reason = snap.capability_reason
      ? isManualWarn
        ? `<div class="update-notice" data-tone="warning">${icon("triangle-alert")}<span>${escape(messageText(snap.capability_reason))}</span></div>`
        : `<p class="muted">${escape(messageText(snap.capability_reason))}</p>`
      : "";
    const autoCheckControl = snap.capability !== "dev_disabled"
      ? `<label class="check"><input type="checkbox" role="switch" id="auto-update-check" ${appState.settings.updates.auto_check ? "checked" : ""}> ${escape(t("update.auto_check"))}</label>`
      : "";

    let statusHtml = "";
    let progressHtml = "";
    let notesUpdate: AvailableUpdate | null = null;
    let actionsHtml = "";

    const renderManualActions = (update: AvailableUpdate, downloadClass: "primary" | "secondary" | "quiet") => {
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
        actionsHtml = `<button type="button" class="primary" data-settings="update-install">${icon("download")}<span>${escape(t("update.install"))}</span></button>${renderManualActions(st.update, "quiet")}${skipBtn}`;
      } else if (isManualWarn) {
        const guideBtn = `<button type="button" class="primary" data-settings="update-guide">${icon("info")}<span>${escape(t("update.how_to_upgrade"))}</span></button>`;
        actionsHtml = `${guideBtn}${renderManualActions(st.update, "secondary")}${skipBtn}`;
      } else {
        actionsHtml = `${renderManualActions(st.update, "primary")}${skipBtn}`;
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
        const guideBtn = isManualWarn
          ? `<button type="button" class="quiet" data-settings="update-guide">${icon("info")}<span>${escape(t("update.how_to_upgrade"))}</span></button>`
          : "";
        actionsHtml = `${checkBtn}${guideBtn}${renderManualActions(st.fallback_update, "quiet")}`;
      } else {
        actionsHtml = checkBtn;
      }
    }

    const notesMarkup = notesUpdate && notesUpdate.notes.trim()
      ? `<details class="release-notes"${notesWasOpen ? " open" : ""}>
          <summary>${escape(t("update.release_notes", { version: notesUpdate.version }))}</summary>
          <div class="release-notes-body answer">${renderSanitizedNotes(notesUpdate.notes)}</div>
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
    await this.ctx.runScoped("auto-update", null, async (isCurrent) => {
      const value = await ipc.setAutoUpdateCheck(enabled);
      this.ctx.replaceSettings(value);
      if (isCurrent()) this.ctx.setStatus(t("update.auto_check_saved"));
    });
    if (input.isConnected) input.checked = appState.settings.updates.auto_check;
  }

  private async changeFollowUps(input: HTMLInputElement) {
    const enabled = input.checked;
    await this.ctx.runScoped("follow-ups", null, async () => {
      this.ctx.replaceSettings(await ipc.setFollowUps(enabled));
    });
    if (input.isConnected) input.checked = Boolean(appState.settings.follow_ups);
  }

  private async changeAnswerPreference(input: HTMLInputElement) {
    const notify = input.id === "notify-hidden";
    const enabled = input.checked;
    await this.ctx.runScoped(input.id, input, async () => {
      this.ctx.replaceSettings(await (notify ? ipc.setNotifyWhenHidden(enabled) : ipc.setHoldAnswerStart(enabled)));
    }, true);
    if (input.isConnected) {
      input.checked = notify ? appState.settings.notify_when_hidden : appState.settings.hold_answer_start;
    }
  }

  private async changeAlwaysOnTop(input: HTMLInputElement) {
    const enabled = input.checked;
    await this.ctx.runScoped("always-on-top", null, async () => {
      this.ctx.replaceSettings(await ipc.setAlwaysOnTop(enabled));
    });
    if (input.isConnected) input.checked = Boolean(appState.settings.always_on_top);
  }

  private async changeHideOnBlur(input: HTMLInputElement) {
    const enabled = input.checked;
    await this.ctx.runScoped("hide-on-blur", null, async () => {
      this.ctx.replaceSettings(await ipc.setHideOnBlur(enabled));
    });
    if (input.isConnected) input.checked = appState.settings.hide_on_blur;
  }

  private async changeAppearance(appearance: Appearance, button: HTMLButtonElement) {
    await this.ctx.runScoped("appearance", button, async () => {
      this.ctx.replaceSettings(await ipc.setAppearance(appearance));
    }, true);
    for (const item of this.ctx.content.querySelectorAll<HTMLButtonElement>('[data-settings="appearance"]')) {
      item.setAttribute("aria-pressed", String(item.dataset.id === (appState.settings.appearance ?? "system")));
    }
  }

  private async changeTextSize(size: TextSize) {
    const input = required<HTMLSelectElement>("#text-size", this.ctx.content);
    await this.ctx.runScoped("text-size", input, async (isCurrent) => {
      this.ctx.replaceSettings(await ipc.setTextSize(size));
      if (isCurrent()) this.ctx.setStatus(t("general.size_applied"));
    }, true);
    if (input.isConnected) {
      input.value = appState.settings.text_size;
      input.scrollIntoView({ block: "nearest" });
    }
  }

  private async changeLanguage(input: HTMLSelectElement) {
    const language = input.value as Language;
    await this.ctx.runScoped("language", null, async (isCurrent) => {
      const value = await ipc.setLanguage(language);
      const shortcut = this.ctx.content.querySelector<HTMLInputElement>('[name="shortcut"]')?.value;
      const call = this.ctx.content.querySelector<HTMLInputElement>('[name="call_shortcut"]')?.value;
      const restoreFocus = document.activeElement === input;
      this.ctx.replaceSettings(value);
      if (!isCurrent()) return;
      if (this.ctx.getTab() === "general") {
        this.render(shortcut, call);
        if (restoreFocus) required("#interface-language", this.ctx.content).focus();
      } else this.ctx.render();
      this.ctx.setStatus(t("general.language_saved"));
    });
    if (input.isConnected) input.value = appState.settings.language;
  }

  onChange(target: EventTarget | null): boolean {
    if (target instanceof HTMLInputElement && (target.id === "hold-answer" || target.id === "notify-hidden")) {
      void this.changeAnswerPreference(target);
      return true;
    }
    if (target instanceof HTMLSelectElement && target.id === "text-size") {
      void this.changeTextSize(target.value as TextSize);
      return true;
    }
    if (target instanceof HTMLInputElement && target.id === "auto-update-check") {
      void this.changeAutoUpdate(target);
      return true;
    }
    if (target instanceof HTMLSelectElement && target.id === "interface-language") {
      void this.changeLanguage(target);
      return true;
    }
    if (target instanceof HTMLInputElement && target.id === "follow-ups") {
      void this.changeFollowUps(target);
      return true;
    }
    if (target instanceof HTMLInputElement && target.id === "always-on-top") {
      void this.changeAlwaysOnTop(target);
      return true;
    }
    if (target instanceof HTMLInputElement && target.id === "hide-on-blur") {
      void this.changeHideOnBlur(target);
      return true;
    }
    return false;
  }

  onKeydown(event: KeyboardEvent): boolean {
    if (!this.recordingShortcut) return false;
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape" && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey) {
      this.stopRecordingShortcut(true);
      this.ctx.setStatus();
      return true;
    }
    const captured = captureShortcut(event);
    if (captured.modifiersOnly) return true;
    if (captured.needsModifier) {
      this.ctx.setStatus(t("general.shortcut_need_modifier"), true);
      return true;
    }
    if (captured.chord) {
      const input = this.recordingShortcut.closest(".shortcut-field")?.querySelector("input");
      if (input) input.value = captured.chord;
      this.stopRecordingShortcut(false);
      this.ctx.setStatus();
      this.ctx.content.querySelector<HTMLButtonElement>('[data-form="shortcut"] [type="submit"]')?.focus();
    }
    return true;
  }

  async onButton(action: string, id: string, button: HTMLButtonElement): Promise<boolean> {
    if (action === "reset-text") {
      await this.changeTextSize("standard");
      return true;
    }
    if (action === "appearance" && (id === "system" || id === "light" || id === "dark")) {
      await this.changeAppearance(id, button);
      return true;
    }
    if (action === "record-shortcut") {
      if (this.recordingShortcut) {
        this.stopRecordingShortcut(true);
        this.ctx.setStatus();
      } else {
        this.recordingShortcut = button;
        this.ctx.setStatus();
        button.setAttribute("aria-pressed", "true");
        button.innerHTML = `${icon("keyboard")}<span>${escape(t("general.shortcut_listening"))}</span>`;
        button.focus();
      }
      return true;
    }
    if (action === "update-check") {
      await this.ctx.runScoped("update-check", button, async (isCurrent) => {
        const snapshot = await ipc.checkForUpdates();
        this.ctx.notifyUpdateState(snapshot);
        if (isCurrent() && this.ctx.getTab() === "general") this.renderUpdatesSection();
      }, true);
      return true;
    }
    if (action === "update-install") {
      await this.ctx.runScoped("update-install", button, async (isCurrent) => {
        const snapshot = await ipc.installUpdate();
        this.ctx.notifyUpdateState(snapshot);
        if (isCurrent() && this.ctx.getTab() === "general") this.renderUpdatesSection();
      });
      return true;
    }
    if (action === "update-cancel") {
      const snapshot = await ipc.cancelUpdateDownload();
      this.ctx.notifyUpdateState(snapshot);
      if (this.ctx.getTab() === "general") this.renderUpdatesSection();
      return true;
    }
    if (action === "update-restart" && id) {
      await this.ctx.requestRestart(id);
      return true;
    }
    if (action === "update-skip" && id) {
      await this.ctx.runScoped("update-skip", button, async (isCurrent) => {
        const value = await ipc.skipUpdateVersion(id);
        this.ctx.replaceSettings(value);
        if (isCurrent()) this.ctx.setStatus(t("update.skipped", { version: id }));
      });
      return true;
    }
    if (action === "update-open-release") {
      await this.ctx.runScoped("update-open", button, async () => {
        await ipc.openReleasePage();
      });
      return true;
    }
    if (action === "update-guide") {
      await this.ctx.showUpdateGuide();
      return true;
    }
    if (action === "update-copy-cmd") {
      const st = appState.updateSnapshot.state;
      const cmd = (st.status === "available" || st.status === "downloading" || st.status === "installing" || st.status === "ready_to_restart")
        ? st.update.manual_command
        : st.status === "error"
          ? st.fallback_update?.manual_command
          : null;
      if (cmd) {
        await this.ctx.runScoped("update-copy", button, async (isCurrent) => {
          await ipc.copyText(cmd);
          if (isCurrent()) this.ctx.setStatus(t("update.copied_command"));
        });
      }
      return true;
    }
    if (action === "quit") {
      await this.ctx.runScoped("quit", button, async () => {
        if (await this.ctx.confirmLeave()) await ipc.quit();
      });
      return true;
    }
    return false;
  }

  async onSubmitShortcut(form: HTMLFormElement, data: FormData, isCurrent: () => boolean) {
    const shortcut = String(data.get("shortcut") ?? "").trim();
    const call = String(data.get("call_shortcut") ?? "").trim();
    await ipc.setShortcut(shortcut, call);
    if (!isCurrent() || !form.isConnected) return;
    required<HTMLInputElement>('[name="shortcut"]', form).defaultValue = shortcut;
    required<HTMLInputElement>('[name="call_shortcut"]', form).defaultValue = call;
    this.ctx.setStatus(t("general.shortcut_saved"));
  }
}
