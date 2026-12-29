import { Channel } from "@tauri-apps/api/core";
import { matchesDictationKeyDown } from "../../features/voice/dictation";
import { ipc } from "../../ipc/commands";
import { AudioVisualizer } from "../../lib/audio_viz";
import {
  confirmAction, dictationModeIcon, dictationShortcutConflict, displayDictationShortcut, displayShortcut,
  errorText, escape, icon, required,
} from "../../lib/dom";
import { formatDecimal, messageText, t } from "../../lib/i18n";
import type { Message, TextKey } from "../../lib/i18n";
import { appState } from "../../state/store";
import type {
  AudioDevices, AudioSettings, DictationMode, DictationShortcut, FishLatency, FishTtsModel,
  FishVoiceSummary, VoiceInputMode,
} from "../../types";
import { keyNames } from "../context";
import type { SettingsContext } from "../context";

export class VoiceTab {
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
  private voiceCatalogDebounce = 0;

  constructor(private ctx: SettingsContext) {}

  onDialogClose() {
    this.stopMicTest();
    window.clearTimeout(this.voiceCatalogDebounce);
    this.voiceCatalogDebounce = 0;
    this.voiceCatalogOpen = false;
    this.voiceCatalogRequest += 1;
  }

  onMicTestEnded(error: Message | null) {
    this.micTestGen += 1;
    this.stopMicTest(false);
    if (error) this.ctx.setStatus(messageText(error), true);
  }

  stopMicTest(notifyBackend = true) {
    this.micTestGen += 1;
    const wasStarting = this.ctx.hasActiveTask("mic-test");
    if (!this.micTestActive) {
      if (notifyBackend && wasStarting) {
        void ipc.stopMicTest().catch(() => {});
      }
      return;
    }
    this.micTestActive = false;
    this.micVisualizer?.stop();
    this.micVisualizer = null;
    if (notifyBackend) {
      void ipc.stopMicTest().catch(() => {});
    }
    const btn = this.ctx.content.querySelector<HTMLButtonElement>('[data-settings="toggle-mic-test"]');
    if (btn) {
      btn.setAttribute("aria-pressed", "false");
      btn.innerHTML = `${icon("mic")}<span>${escape(t("voice.mic_test"))}</span>`;
    }
  }

  render() {
    this.ctx.content.innerHTML = `
      <div class="stack voice-settings">
        <form data-form="fish-key" class="stack compact"></form>
        <form data-form="voice" class="stack general-section"></form>
      </div>`;
    this.renderKey();
    this.renderAudio();
  }

  // Saving either form must leave the other one (including any unsaved credential) intact.
  private renderKey() {
    const keyState = appState.settings.fish_audio_key_state;
    required('[data-form="fish-key"]', this.ctx.content).innerHTML = `
          <p class="muted">${escape(t("voice.audio_policy"))}</p>
          <details class="voice-section" id="fish-credentials">
          <summary>${escape(t("voice.fish_key_title"))} · ${escape(t(keyState === "missing" ? "connection.key_missing_short" : keyNames[keyState]))}</summary>
          <div class="stack compact">
          <p class="muted">${escape(t("voice.fish_key_help"))}</p>
          <label>${escape(t("voice.fish_key"))}
            <input name="key" type="password" aria-required="true" autocomplete="new-password" spellcheck="false" placeholder="${escape(t(keyNames[keyState]))}">
          </label>
          <label class="check"><input name="session_only" type="checkbox"${keyState === "session" ? " checked" : ""}> ${escape(t("tools.session_only"))}</label>
          <div class="form-actions">
            <button class="primary" type="submit">${escape(t("voice.save_key"))}</button>
            <button class="secondary" type="button" data-settings="test-fish-key">${escape(t("voice.test_key"))}</button>
            ${keyState !== "missing" ? `<button class="quiet danger" type="button" data-settings="clear-fish-key">${escape(t("voice.remove_key"))}</button>` : ""}
          </div>
          </div></details>`;
  }

  focusKey() {
    required<HTMLDetailsElement>("#fish-credentials", this.ctx.content).open = true;
    required('[data-form="fish-key"] [name="key"]', this.ctx.content).focus();
  }

  private renderAudio() {
    const a = appState.settings.audio;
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
        ? [`<option value="${a.dictation_silence_ms}" selected>${formatDecimal(a.dictation_silence_ms / 1000)} s</option>`]
        : []),
    ].join("");

    const form = required<HTMLFormElement>('[data-form="voice"]', this.ctx.content);
    const expanded = new Set([...form.querySelectorAll<HTMLDetailsElement>("details[open][data-section]")].map(el => el.dataset.section));
    const section = (id: string, title: TextKey) => `<details class="voice-section" data-section="${id}"${expanded.has(id) ? " open" : ""}>
      <summary>${escape(t(title))}</summary><div class="stack">`;
    form.innerHTML = `
          <h2>${escape(t("voice.voice_prefs"))}</h2>
          <p class="muted">${escape(t("settings.save_section"))}</p>
          ${section("dictation", "voice.dictation_section")}
          <fieldset class="mode-cards-group">
            <legend>${escape(t("voice.dictation_mode"))}</legend>
            <div class="mode-cards">${modeCardsHtml}</div>
          </fieldset>

          <div class="field-pair">
            <label>${escape(t("voice.dictation_shortcut"))}
              <select name="dictation_shortcut" id="voice-dictation-shortcut">
                <option value="disabled"${a.dictation_shortcut === "disabled" ? " selected" : ""}>${escape(t("voice.shortcut_off"))}</option>
                <option value="primary_shift_v"${a.dictation_shortcut === "primary_shift_v" ? " selected" : ""}>${escape(t("voice.shortcut_primary_shift_v", { combo: displayDictationShortcut("primary_shift_v") }))}</option>
                <option value="primary_shift_space"${a.dictation_shortcut === "primary_shift_space" ? " selected" : ""}>${escape(t("voice.shortcut_primary_shift_space", { combo: displayDictationShortcut("primary_shift_space") }))}</option>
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
          <p id="dictation-shortcut-conflict" class="warn-text" role="status" hidden></p>
          <p class="muted">${escape(t("voice.dictation_shortcut_help"))}</p>
          <div class="row wrap">
            <button type="button" id="try-dictation" class="secondary">${escape(t("voice.shortcut_try"))}</button>
            <span class="muted" id="dictation-test-result" role="status"></span>
          </div>

          <label data-auto-stop-only>${escape(t("voice.dictation_silence"))}
            <select name="dictation_silence_ms">${silenceOptionsHtml}</select>
          </label>

          <div class="stack compact">
            <label class="check"><input type="checkbox" role="switch" name="auto_send_dictation"${checked(a.auto_send_dictation)}> ${escape(t("voice.auto_send"))}</label>
            <label class="check"><input type="checkbox" role="switch" name="dictation_sounds"${checked(a.dictation_sounds)}> ${escape(t("voice.dictation_sounds"))}</label>
          </div>

          </div></details>
          ${section("calls", "voice.behavior_section")}
          <label>${escape(t("voice.call_engine"))}
            <select name="call_engine" aria-describedby="call-engine-note">
              <option value="cascade"${a.call_engine !== "live3" ? " selected" : ""}>${escape(t("voice.cascade"))}</option>
              <option value="live3"${a.call_engine === "live3" ? " selected" : ""}>${escape(t("voice.live3"))}</option>
            </select>
          </label>
          <p class="muted" id="call-engine-note">${escape(t("voice.live3_hint"))}</p>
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
            <label class="check"><input type="checkbox" role="switch" name="echo_cancellation"${checked(a.echo_cancellation)}> ${escape(t("voice.echo_cancel"))}</label>
            <label class="check"><input type="checkbox" role="switch" name="barge_in"${checked(a.barge_in)}> ${escape(t("voice.barge_in"))}</label>
            <label class="check"><input type="checkbox" role="switch" name="expressive_cues"${checked(a.expressive_cues)}> ${escape(t("voice.expressive_cues"))}</label>
            <label class="check"><input type="checkbox" role="switch" name="stop_mic_on_hide"${checked(a.stop_mic_on_hide)}> ${escape(t("voice.stop_on_hide"))}</label>
          </div>

          </div></details>
          ${section("output", "voice.output_section")}
          <div class="field-pair">
            <label>${escape(t("voice.model"))}
              <select name="tts_model" aria-describedby="voice-model-detail">
                ${["s3-pro", "drama-3", "s3-pro-free"].map((model) =>
                  `<option value="${model}"${a.tts_model === model ? " selected" : ""}>${model}</option>`).join("")}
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

          <p id="voice-model-detail" class="muted"></p>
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
            <span id="voice-speed-label">${escape(t("voice.speed", { value: formatDecimal(a.tts_speed, 2) }))}</span>
            <input type="range" name="tts_speed" min="0.7" max="1.5" step="0.05" value="${a.tts_speed.toFixed(2)}">
          </label>

          <details class="capabilities" data-drama-only>
            <summary>${escape(t("voice.advanced_drama"))}</summary>
            <div class="stack compact">
              <label class="range-field">
                <span id="voice-temp-label">${escape(t("voice.drama_temp", { value: formatDecimal(a.drama_temperature, 2) }))}</span>
                <input type="range" name="drama_temperature" min="0" max="1" step="0.05" value="${a.drama_temperature.toFixed(2)}">
              </label>
              <label class="range-field">
                <span id="voice-topp-label">${escape(t("voice.drama_top_p", { value: formatDecimal(a.drama_top_p, 2) }))}</span>
                <input type="range" name="drama_top_p" min="0" max="1" step="0.05" value="${a.drama_top_p.toFixed(2)}">
              </label>
            </div>
          </details>

          </div></details>
          ${section("devices", "voice.devices_section")}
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

          </div></details>
          <div class="form-actions voice-save">
            <button class="primary" type="submit">${escape(t("voice.save"))}</button>
            <button type="button" class="quiet" data-settings="reset-voice">${escape(t("settings.discard_here"))}</button>
          </div>`;

    const test = required<HTMLButtonElement>("#try-dictation", form);
    const result = required("#dictation-test-result", form);
    const shortcut = () => required<HTMLSelectElement>("#voice-dictation-shortcut", form).value as DictationShortcut;
    test.addEventListener("click", () => {
      test.focus();
      result.textContent = t("voice.shortcut_wait", { shortcut: displayDictationShortcut(shortcut()) });
    });
    test.addEventListener("keydown", (event) => {
      if (!matchesDictationKeyDown(event, shortcut())) return;
      event.preventDefault();
      event.stopPropagation();
      result.textContent = t("voice.shortcut_ok");
    });
    required('details[data-section="devices"]', form).addEventListener("toggle", (event) => {
      if (!(event.target as HTMLDetailsElement).open) this.stopMicTest();
    });
    this.syncVoiceModelFields();
    this.syncShortcutConflict();
    if (this.voiceCatalogOpen) this.renderVoiceCatalogItems();
    void this.refreshAudioDevices();
  }

  /** Warns when the chosen dictation shortcut is also the global shortcut, which takes the key first. */
  syncShortcutConflict() {
    const select = this.ctx.content.querySelector<HTMLSelectElement>("#voice-dictation-shortcut");
    const warning = this.ctx.content.querySelector<HTMLElement>("#dictation-shortcut-conflict");
    if (!select || !warning) return;
    const conflict = dictationShortcutConflict(select.value as DictationShortcut, appState.shortcut);
    const text = conflict ? t("voice.dictation_shortcut_conflict", { shortcut: displayShortcut(conflict) })
      : select.value === "primary_shift_v" ? t("voice.shortcut_paste") : "";
    if (warning.textContent !== text) warning.textContent = text;
    warning.hidden = !text;
    required<HTMLButtonElement>("#try-dictation", this.ctx.content).disabled = Boolean(conflict) || select.value === "disabled";
    required("#dictation-test-result", this.ctx.content).textContent = "";
    if (text) select.setAttribute("aria-describedby", warning.id);
    else select.removeAttribute("aria-describedby");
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
    const gen = this.ctx.getRenderGeneration();
    try {
      const devices = await ipc.listAudioDevices();
      if (!this.ctx.dialog.open || this.ctx.getRenderGeneration() !== gen || this.ctx.getTab() !== "voice") return;
      this.audioDevices = devices;
      const inSel = this.ctx.content.querySelector<HTMLSelectElement>("#voice-input-device");
      const outSel = this.ctx.content.querySelector<HTMLSelectElement>("#voice-output-device");
      if (inSel) {
        const cur = inSel.value;
        inSel.innerHTML = this.audioDeviceOptions("input", cur);
        inSel.value = cur;
        for (const opt of inSel.options) opt.defaultSelected = opt.value === (appState.settings.audio.input_device ?? "");
      }
      if (outSel) {
        const cur = outSel.value;
        outSel.innerHTML = this.audioDeviceOptions("output", cur);
        outSel.value = cur;
        for (const opt of outSel.options) opt.defaultSelected = opt.value === (appState.settings.audio.output_device ?? "");
      }
    } catch {
      // Non-fatal: keep "System default" selectable
    }
  }

  private syncVoiceModelFields() {
    const form = this.ctx.content.querySelector<HTMLFormElement>('[data-form="voice"]');
    if (!form) return;
    const model = required<HTMLSelectElement>('[name="tts_model"]', form).value as FishTtsModel;
    required("#voice-model-detail", form).textContent = t(model === "s3-pro" ? "voice.model_s3_pro"
      : model === "s3-pro-free" ? "voice.model_s3_pro_free" : "voice.model_drama_3");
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
    const status = this.ctx.content.querySelector<HTMLElement>("#voice-catalog-status");
    if (status) status.textContent = t("voice.catalog_loading");
    try {
      const result = await ipc.listFishVoices({
        query: this.voiceCatalogQuery,
        language: null,
        selfOnly: this.voiceCatalogScope === "mine",
        licensedOnly: this.voiceCatalogScope === "licensed",
        page,
      });
      if (token !== this.voiceCatalogRequest || !this.ctx.dialog.open || this.ctx.getTab() !== "voice") return;
      this.voiceCatalogPage = result.page;
      this.voiceCatalogHasMore = result.has_more;
      this.voiceCatalogItems = append ? [...this.voiceCatalogItems, ...result.items] : result.items;
      this.renderVoiceCatalogItems();
      if (status) status.textContent = "";
    } catch (error) {
      if (token !== this.voiceCatalogRequest || !this.ctx.dialog.open || this.ctx.getTab() !== "voice") return;
      if (status) status.textContent = errorText(error);
    }
  }

  private renderVoiceCatalogItems() {
    const results = this.ctx.content.querySelector<HTMLElement>("#voice-catalog-results");
    if (!results) return;
    const currentId = this.ctx.content.querySelector<HTMLInputElement>('[data-form="voice"] [name="voice_id"]')?.value.trim() ?? "";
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

  private syncSelectedVoiceLabel(form: HTMLFormElement) {
    const id = required<HTMLInputElement>('[name="voice_id"]', form).value.trim();
    const name = required<HTMLInputElement>('[name="voice_name"]', form).value.trim();
    const label = form.querySelector<HTMLElement>("#voice-selected-label");
    if (!label) return;
    if (id) {
      label.innerHTML = `${escape(name || id)} · <button type="button" class="inline-link" data-settings="clear-voice-id">${escape(t("voice.voice_clear"))}</button>`;
    } else {
      label.textContent = t("voice.default_voice");
    }
  }

  onChange(target: EventTarget | null) {
    if (target instanceof HTMLInputElement && target.name === "dictation_mode") this.syncVoiceModelFields();
    if (target instanceof HTMLSelectElement && target.name === "tts_model") this.syncVoiceModelFields();
    if (target instanceof HTMLSelectElement && target.name === "dictation_shortcut") this.syncShortcutConflict();
  }

  onInput(input: HTMLInputElement | HTMLTextAreaElement) {
    if (input.name === "voice_id" && input.form) {
      const id = input.value.trim();
      const matched = id ? this.voiceCatalogItems.find((item) => item.id === id) : undefined;
      required<HTMLInputElement>('[name="voice_name"]', input.form).value = matched?.title ?? "";
      this.syncSelectedVoiceLabel(input.form);
      if (this.voiceCatalogOpen) this.renderVoiceCatalogItems();
    }
    if (input.name === "tts_speed") {
      const label = this.ctx.content.querySelector("#voice-speed-label");
      if (label) label.textContent = t("voice.speed", { value: formatDecimal(Number(input.value), 2) });
    }
    if (input.name === "drama_temperature") {
      const label = this.ctx.content.querySelector("#voice-temp-label");
      if (label) label.textContent = t("voice.drama_temp", { value: formatDecimal(Number(input.value), 2) });
    }
    if (input.name === "drama_top_p") {
      const label = this.ctx.content.querySelector("#voice-topp-label");
      if (label) label.textContent = t("voice.drama_top_p", { value: formatDecimal(Number(input.value), 2) });
    }
    if (input.id === "voice-catalog-filter") {
      this.voiceCatalogQuery = input.value;
      window.clearTimeout(this.voiceCatalogDebounce);
      this.voiceCatalogDebounce = window.setTimeout(() => {
        this.voiceCatalogDebounce = 0;
        void this.loadVoiceCatalog(1, false);
      }, 250);
    }
  }

  async onButton(action: string, id: string, button: HTMLButtonElement): Promise<boolean> {
    if (action === "reset-voice") {
      if (!await confirmAction(t("settings.discard_here"), t("app.discard_detail"), t("settings.discard_here"), true)) return true;
      this.stopMicTest();
      this.renderAudio();
      required('[data-settings="reset-voice"]', this.ctx.content).focus();
      return true;
    }
    if (action === "clear-fish-key") {
      await this.ctx.runScoped("fish-key", button, async (isCurrent) => {
        if (!await confirmAction(
          t("voice.remove_key_title"), t("voice.remove_key_detail"), t("voice.remove_key"), true,
        )) return;
        this.ctx.replaceSettings(await ipc.saveFishAudioKey(null, false));
        if (!isCurrent()) return;
        this.renderKey();
        this.focusKey();
        this.ctx.setStatus(t("voice.fish_key_removed"));
      });
      return true;
    }
    if (action === "test-fish-key") {
      const form = button.form;
      const draftKey = form ? (new FormData(form).get("key")?.toString().trim() || null) : null;
      await this.ctx.runScoped("fish-key-test", button, async (isCurrent) => {
        await ipc.testFishAudioKey(draftKey, false);
        if (isCurrent()) this.ctx.setStatus(t("voice.fish_key_tested"));
      }, true);
      return true;
    }
    if (action === "browse-voices") {
      window.clearTimeout(this.voiceCatalogDebounce);
      this.voiceCatalogDebounce = 0;
      this.voiceCatalogOpen = !this.voiceCatalogOpen;
      button.setAttribute("aria-expanded", String(this.voiceCatalogOpen));
      const box = this.ctx.content.querySelector<HTMLElement>("#voice-catalog");
      if (box) box.hidden = !this.voiceCatalogOpen;
      if (this.voiceCatalogOpen) {
        await this.loadVoiceCatalog(1, false);
        this.ctx.content.querySelector<HTMLInputElement>("#voice-catalog-filter")?.focus();
      }
      return true;
    }
    if (action === "voice-scope" && (id === "licensed" || id === "community" || id === "mine")) {
      window.clearTimeout(this.voiceCatalogDebounce);
      this.voiceCatalogDebounce = 0;
      this.voiceCatalogScope = id;
      for (const b of this.ctx.content.querySelectorAll<HTMLButtonElement>('[data-settings="voice-scope"]')) {
        b.setAttribute("aria-pressed", String(b.dataset.id === id));
      }
      await this.loadVoiceCatalog(1, false);
      return true;
    }
    if (action === "voice-catalog-more") {
      await this.loadVoiceCatalog(this.voiceCatalogPage + 1, true);
      return true;
    }
    if (action === "pick-voice" && id) {
      const form = this.ctx.content.querySelector<HTMLFormElement>('[data-form="voice"]');
      if (form) {
        const name = button.dataset.name ?? id;
        required<HTMLInputElement>('[name="voice_id"]', form).value = id;
        required<HTMLInputElement>('[name="voice_name"]', form).value = name;
        this.syncSelectedVoiceLabel(form);
        this.renderVoiceCatalogItems();
      }
      return true;
    }
    if (action === "clear-voice-id") {
      const form = this.ctx.content.querySelector<HTMLFormElement>('[data-form="voice"]');
      if (form) {
        required<HTMLInputElement>('[name="voice_id"]', form).value = "";
        required<HTMLInputElement>('[name="voice_name"]', form).value = "";
        this.syncSelectedVoiceLabel(form);
        this.renderVoiceCatalogItems();
      }
      return true;
    }
    if (action === "preview-voice") {
      const form = this.ctx.content.querySelector<HTMLFormElement>('[data-form="voice"]');
      if (!form) return true;
      const data = new FormData(form);
      const model = String(data.get("tts_model") ?? "s3-pro") as FishTtsModel;
      const voiceId = String(data.get("voice_id") ?? "").trim();
      const speed = Number(data.get("tts_speed") ?? 1.0);
      await this.ctx.runScoped("preview-voice", button, async () => {
        await ipc.previewVoice(model, voiceId, speed);
      }, true);
      return true;
    }
    if (action === "toggle-mic-test") {
      if (this.micTestActive) {
        this.stopMicTest();
        return true;
      }
      const canvas = this.ctx.content.querySelector<HTMLCanvasElement>("#mic-test-canvas");
      const device = this.ctx.content.querySelector<HTMLSelectElement>("#voice-input-device")?.value || null;
      if (!canvas) return true;
      const channel = new Channel<ArrayBuffer>();
      const viz = new AudioVisualizer(canvas, "meter");
      channel.onmessage = (frame) => viz.pushFrame(frame);
      const gen = ++this.micTestGen;
      await this.ctx.runScoped("mic-test", button, async (isCurrent) => {
        const started = await ipc.startMicTest(device, channel);
        if (!started || !isCurrent() || this.micTestGen !== gen) {
          viz.stop();
          if (started) void ipc.stopMicTest().catch(() => {});
          return;
        }
        this.micTestActive = true;
        this.micVisualizer = viz;
        viz.start();
        button.setAttribute("aria-pressed", "true");
        button.innerHTML = `${icon("square")}<span>${escape(t("voice.mic_test_stop"))}</span>`;
      }, true);
      return true;
    }
    return false;
  }

  async onSubmitFishKey(data: FormData, isCurrent: () => boolean) {
    const key = String(data.get("key") ?? "").trim();
    if (!key) throw new Error(t("voice.key_needed"));
    this.ctx.replaceSettings(await ipc.saveFishAudioKey(key, data.has("session_only")));
    if (!isCurrent()) return;
    this.renderKey();
    required("#fish-credentials summary", this.ctx.content).focus();
    this.ctx.setStatus(t("voice.fish_key_saved"));
  }

  async onSubmitVoice(data: FormData, isCurrent: () => boolean) {
    const field = (name: string) => String(data.get(name) ?? "");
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
      dictation_shortcut: (field("dictation_shortcut") || "disabled") as DictationShortcut,
      dictation_silence_ms: Number(field("dictation_silence_ms") || "1800"),
      dictation_sounds: data.has("dictation_sounds"),
      auto_send_dictation: data.has("auto_send_dictation"),
      call_engine: field("call_engine") === "live3" ? "live3" : "cascade",
      voice_input_mode: (field("voice_input_mode") || "hands_free") as VoiceInputMode,
      echo_cancellation: data.has("echo_cancellation"),
      barge_in: data.has("barge_in"),
      stop_mic_on_hide: data.has("stop_mic_on_hide"),
      input_device: field("input_device").trim() || null,
      output_device: field("output_device").trim() || null,
    };
    this.ctx.replaceSettings(await ipc.saveAudioSettings(audio));
    if (!isCurrent()) return;
    this.renderAudio();
    required('[data-form="voice"] [type="submit"]', this.ctx.content).focus();
    this.ctx.setStatus(t("voice.saved"));
  }
}
