import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import DOMPurify from "dompurify";
import { Marked } from "marked";
import type { Token, Tokens, TokensList } from "marked";
import { AudioVisualizer } from "./audio_viz";
import {
  confirmAction, dictationModeIcon, dictationModeLabel, displayDictationShortcut,
  displayShortcut, errorText, escape, formatBytes, icon, primaryShortcut, required,
} from "./dom";
import { localizeMarkup, messageText, setLanguage, t } from "./i18n";
import type { TextKey } from "./i18n";
import { SettingsPanel } from "./settings";
import type { SettingsTab } from "./settings";
import { searchRoute } from "./types";
import type {
  Bootstrap, Citation, DictationMode, DictationResult, DictationShortcut, Event, Session,
  Settings, Shortcut, Skill, Turn, UpdateSnapshot, VoiceEvent, VoiceInputMode, VoiceSnapshot,
} from "./types";
import "./style.css";

const markdownEngine = new Marked();
markdownEngine.use({
  renderer: {
    heading({ tokens, depth }: Tokens.Heading): string {
      const level = Math.min(6, depth + 2);
      return `<h${level}>${this.parser.parseInline(tokens)}</h${level}>\n`;
    },
    link({ href, tokens }: Tokens.Link): string {
      const label = this.parser.parseInline(tokens);
      const url = typeof href === "string" ? href.trim() : "";
      if (!/^https?:\/\//i.test(url)) return label;
      const escaped = escape(url);
      if (label.trim() === escaped || label.trim() === url) return escaped;
      return `${label} (${escaped})`;
    },
  },
});

const ALLOWED_MD_TAGS = [
  "p", "br", "strong", "em", "del", "ul", "ol", "li", "pre", "code",
  "blockquote", "hr", "h3", "h4", "h5", "h6", "table", "thead", "tbody", "tr", "th", "td",
];

function renderSanitizedNotes(markdown: string): string {
  const html = markdownEngine.parse(markdown) as string;
  return DOMPurify.sanitize(html, { ALLOWED_TAGS: ALLOWED_MD_TAGS, ALLOWED_ATTR: [] });
}

const CONNECTION_ERROR_KEYS = new Set([
  "error.key_required", "error.http_auth", "error.vault_locked", "error.credential_access",
  "error.http_not_found", "error.http_parameters", "error.vision_required",
  "error.api_base", "error.api_base_https", "error.api_base_parts",
  "error.dialect", "error.workspace",
]);
const TOOLS_ERROR_KEYS = new Set(["error.search_key", "error.provider_search_empty"]);
const SKILL_ERROR_KEYS = new Set(["error.skill_disabled", "error.retry_skill", "error.retry_skill_deleted"]);
const ROUTE_ERROR_KEYS = new Set(["error.connection_changed", "error.turn_route", "error.turn_count"]);
const VOICE_ERROR_KEYS = new Set([
  "error.fish_key_missing", "error.mic_permission", "error.mic_missing",
  "error.audio_device", "error.audio_unavailable", "error.voice_id_invalid",
]);

const root = required<HTMLDivElement>("#app");
root.innerHTML = `
<main class="panel initializing" aria-label="Velt">
  <header class="bar" data-tauri-drag-region>
    <h1 class="wordmark" data-tauri-drag-region><span class="brand">${icon("terminal")}</span><span data-tauri-drag-region>Velt</span></h1>
    <div id="voice-pill" class="voice-pill" hidden><span class="voice-dot" aria-hidden="true"></span><span id="voice-pill-text"></span></div>
    <div class="window-actions">
      <button type="button" class="icon-button" id="new-chat-button" data-action="new" data-label="app.new_chat">${icon("plus")}</button>
      <button type="button" class="icon-button" id="settings-button" data-action="settings" data-label="app.settings">${icon("settings-2")}</button>
      <span class="divider"></span>
      <button type="button" class="icon-button" data-action="hide" data-label="app.hide" data-title="app.hide_hint">${icon("x")}</button>
    </div>
  </header>
  <section class="setup" id="setup" aria-labelledby="setup-title" hidden>
    <h2 id="setup-title" data-text="app.connect"></h2>
    <p data-text="app.connect_detail"></p>
    <button type="button" class="primary" data-action="settings" data-text="connection.new"></button>
  </section>
  <div class="feed-wrap" id="feed-wrap" hidden>
    <section class="feed" id="feed" data-label="app.conversation" tabindex="0"></section>
    <button type="button" id="latest" class="quiet latest" data-action="latest" hidden>${icon("arrow-down")}<span data-text="app.latest"></span></button>
  </div>
  <p id="answer-updates" class="sr-only" role="status" aria-atomic="true"></p>
  <div class="composer-wrap">
    <div id="update-banner" role="status" aria-atomic="true" class="update-banner" hidden>
      <span id="update-banner-text"></span>
      <div class="update-banner-actions">
        <button type="button" class="quiet" id="update-banner-cta" data-action="update-view"></button>
        <button type="button" class="mini" data-action="dismiss-update" data-label="update.dismiss_banner">${icon("x")}</button>
      </div>
    </div>
    <div id="context-notice" class="context-notice" data-text="app.context_trimmed" hidden></div>
    <p id="panel-status" role="status" aria-atomic="true" class="panel-status"></p>
    <div id="panel-alert" role="alert" aria-atomic="true" class="panel-alert" hidden>
      <span id="panel-alert-text"></span>
      <div class="panel-alert-actions">
        <button type="button" class="quiet" id="panel-alert-action" data-action="open-voice-settings" data-text="voice.settings_open" hidden></button>
        <button type="button" class="mini" data-action="dismiss-alert" data-label="app.dismiss_error">${icon("x")}</button>
      </div>
    </div>
    <div id="voice-caption" class="voice-caption" hidden></div>
    <section id="voice-dock" class="voice-dock" aria-label="Voice call" hidden>
      <div id="voice-dock-attachments" class="attachments" hidden></div>
      <div class="voice-dock-top">
        <canvas id="voice-call-canvas" class="voice-canvas" aria-hidden="true"></canvas>
        <div class="voice-dock-meta">
          <strong id="voice-dock-state"></strong>
          <small id="voice-dock-hint" class="muted"></small>
        </div>
      </div>
      <div class="voice-dock-controls">
        <button type="button" class="chip-button" data-action="attach-file" data-label="app.attach" data-title="app.attach">${icon("paperclip")}<span data-text="app.attach"></span></button>
        <button type="button" class="secondary" id="voice-mute-btn" data-action="voice-mute" aria-pressed="false">${icon("mic")}<span id="voice-mute-label" data-text="voice.mute"></span></button>
        <div class="mode-toggle voice-mode-toggle" role="group" data-label="voice.behavior_section">
          <button type="button" id="voice-mode-auto" data-action="voice-input-mode" data-id="hands_free" aria-pressed="true" data-text="voice.handsfree"></button>
          <button type="button" id="voice-mode-ptt" data-action="voice-input-mode" data-id="push_to_talk" aria-pressed="false" data-text="voice.ptt"></button>
        </div>
        <button type="button" class="secondary voice-ptt-hold-btn" id="voice-ptt-hold-btn" hidden>${icon("hand")}<span id="voice-ptt-hold-label" data-text="voice.call_ptt_hold"></span></button>
        <button type="button" class="secondary" id="voice-interrupt-btn" data-action="voice-interrupt" hidden>${icon("square")}<span data-text="voice.interrupt"></span></button>
        <button type="button" class="primary danger-solid voice-end-btn" id="voice-end-btn" data-action="voice-end">${icon("x")}<span data-text="voice.call_end"></span></button>
      </div>
    </section>
    <form id="composer" class="composer">
      <div id="attachments" class="attachments" hidden></div>
      <textarea id="question" data-label="app.question" aria-describedby="compose-hint" rows="1" maxlength="16000" spellcheck="true"></textarea>
      <span class="sr-only" id="compose-hint" data-text="app.send_hint"></span>
      <div id="dictation-bar" class="dictation-bar" hidden>
        <div class="dictation-left">
          <span class="voice-dot recording" id="dictation-dot" aria-hidden="true"></span>
          <span id="dictation-spinner" class="dictation-spinner" hidden>${icon("loader-circle")}</span>
          <span id="dictation-timer" class="dictation-timer">0:00</span>
        </div>
        <canvas id="dictation-canvas" class="voice-canvas dictation-canvas" aria-hidden="true"></canvas>
        <span id="dictation-hint" class="dictation-hint muted" hidden></span>
        <div class="dictation-actions">
          <button type="button" class="quiet" id="dictation-cancel" data-action="dictate-cancel" data-label="voice.dictate_cancel"><span data-text="app.cancel"></span></button>
          <button type="button" class="primary" id="dictation-done" data-action="dictate-stop" data-label="voice.dictate_stop">${icon("check")}<span data-text="voice.dictate_stop"></span></button>
        </div>
      </div>
      <div class="composer-actions" id="composer-actions">
        <div class="tools" id="composer-tools">
          <div class="popover-anchor">
            <button type="button" class="chip-button" data-action="attach-menu" id="attach-button" data-label="app.attach" data-title="app.attach" aria-controls="attach-menu" aria-expanded="false">${icon("paperclip")}<span data-text="app.attach"></span></button>
            <div id="attach-menu" class="popover" role="menu" data-label="app.attach" hidden>
              <button type="button" role="menuitem" data-action="attach-file">${icon("paperclip")}<span data-text="app.choose_file"></span></button>
              <button type="button" role="menuitem" data-action="paste-image">${icon("image")}<span data-text="app.paste_image"></span></button>
              <button type="button" role="menuitem" data-action="paste-text">${icon("clipboard")}<span data-text="app.paste_text"></span></button>
            </div>
          </div>
          <div class="popover-anchor">
            <button type="button" class="chip-button" data-action="skills-menu" id="skill-button" data-label="tab.skills" data-title="tab.skills" aria-controls="skills-menu" aria-expanded="false">${icon("book-open")}<span data-text="tab.skills"></span></button>
            <div class="popover skill-popover" id="skills-menu" role="dialog" data-label="tab.skills" hidden>
              <input id="filter-skills" type="search" data-placeholder="app.find_skill" data-label="app.filter_skills">
              <div id="skill-options"></div>
            </div>
          </div>
        </div>
        <div class="ptt-inline" id="ptt-inline" hidden>
          <span class="voice-dot recording" id="ptt-dot" aria-hidden="true"></span>
          <span id="ptt-timer" class="dictation-timer">0:00</span>
          <canvas id="ptt-canvas" class="voice-canvas dictation-canvas" aria-hidden="true"></canvas>
          <span id="ptt-hint" class="dictation-hint muted"></span>
        </div>
        <div class="send-group">
          <div class="profile-picker" id="profile-picker" hidden><select data-label="app.model_connection" id="profile"></select>${icon("chevron-down")}</div>
          <button type="button" class="icon-button mic-button" id="dictate-button" data-action="dictate-start" data-label="voice.dictate">${icon("mic")}</button>
          <button type="button" class="send voice-call-button" id="voice-call-button" data-action="voice-start" data-label="voice.call_start" hidden>${icon("audio-lines")}</button>
          <button class="send" type="submit" id="send" data-label="app.send" data-title="app.send_hint"><span id="send-label" data-text="app.send_short"></span>${icon("arrow-up")}</button>
          <button class="send stop" type="button" data-action="stop" id="stop" data-label="app.stop" hidden><span data-text="app.stop_short"></span>${icon("square")}</button>
        </div>
      </div>
    </form>
    <footer class="foot">
      <div class="session-info"><span data-text="app.temporary"></span>
        <span id="search-availability" class="tool-availability" hidden>${icon("globe")}<span id="search-availability-label"></span></span>
        <div class="popover-anchor" id="dictation-mode-wrap" hidden>
          <button type="button" class="foot-mode-button" id="dictation-mode-button" data-action="dictation-mode-menu" data-label="voice.dictation_mode_switch" aria-controls="dictation-mode-menu" aria-expanded="false">
            <span id="dictation-mode-icon" aria-hidden="true"></span>
            <span id="dictation-mode-label"></span>
            ${icon("chevron-down")}
          </button>
          <div id="dictation-mode-menu" class="popover dictation-mode-popover" role="menu" data-label="voice.dictation_mode" hidden></div>
        </div>
      </div>
      <span id="shortcut"></span>
    </footer>
  </div>
  <div id="drop-overlay" class="drop-overlay" aria-hidden="true" hidden>
    <div class="drop-card">${icon("paperclip")}<span data-text="app.drop_files"></span></div>
  </div>
</main>
<dialog id="settings" aria-labelledby="settings-title">
  <div class="settings-shell">
    <div class="settings-head"><h1 id="settings-title" data-text="app.settings"></h1><button type="button" class="icon-button" data-settings="close" data-label="app.close_settings" data-title="app.close_settings">${icon("x")}</button></div>
    <div class="tabs" role="tablist" data-label="app.settings_sections">
      ${(["connections", "skills", "tools", "voice", "general"] as const).map((tab) =>
        `<button type="button" role="tab" id="tab-${tab}" data-settings="tab" data-tab="${tab}" data-text="tab.${tab}" aria-controls="settings-content"></button>`).join("")}
    </div>
    <div id="settings-content" class="settings-content" role="tabpanel"></div>
    <p id="settings-status" class="settings-status" role="status" aria-atomic="true"></p>
  </div>
</dialog>`;
localizeMarkup(root);

const panelRoot = required<HTMLElement>(".panel");
const composer = required<HTMLFormElement>("#composer");
const question = required<HTMLTextAreaElement>("#question");
const feedWrap = required<HTMLDivElement>("#feed-wrap");
const feed = required<HTMLElement>("#feed");
const settingsDialog = required<HTMLDialogElement>("#settings");

interface RenderedBlock {
  raw: string;
  node: HTMLDivElement;
}
const blockCache = new WeakMap<HTMLElement, RenderedBlock[]>();
const copyTimers = new WeakMap<HTMLElement, number>();
let lightboxId = 0;

let session: Session = { sequence: 0, profile_id: null, draft: "", attachments: [], turns: [], active_id: null, context_trimmed: false };
let settings: Settings = {
  language: "en", profiles: [], selected_profile: "",
  search_key_states: { brave: "missing", serper: "missing", exa: "missing", tavily: "missing" },
  shortcut: "Ctrl+Alt+Space", disabled_skills: [],
  updates: { auto_check: true, skipped_version: null, last_checked_at: null },
  audio: {
    tts_model: "s3-pro", tts_latency: "balanced", voice_id: "", voice_name: "",
    tts_speed: 1.0, drama_temperature: 0.7, drama_top_p: 0.7, expressive_cues: false,
    stt_language: null, dictation_mode: "toggle", dictation_shortcut: "primary_shift_v",
    dictation_silence_ms: 1800, dictation_sounds: true,
    auto_send_dictation: false, voice_input_mode: "hands_free",
    echo_cancellation: true, barge_in: true, stop_mic_on_hide: true,
    input_device: null, output_device: null,
  },
  fish_audio_key_state: "missing",
};
let voice: VoiceSnapshot = {
  mode: "idle", phase: "idle", model: "s3-pro", input_mode: "hands_free", dictation_mode: "toggle",
  turn_id: null, mic_active: false, muted: false, ptt_active: false, status: null, error: null,
};
let dictationVisualizer: AudioVisualizer | null = null;
let callVisualizer: AudioVisualizer | null = null;
let startingVoiceCall = false;
let dictationStartMs = 0;
let dictationTimer = 0;
let spacePttHeld = false;
let spacePttConsumed = false;
let callPointerPttId: number | null = null;

const PTT_MIN_HOLD_MS = 220;
const HYBRID_HOLD_THRESHOLD_MS = 300;
const PTT_POST_ROLL_MS = 280;
const PTT_CANCEL_DISTANCE_PX = 72;
const PTT_CANCEL_HYSTERESIS_PX = 56;
const MODIFIER_CODES = new Set([
  "ControlLeft", "ControlRight", "AltLeft", "AltRight",
  "ShiftLeft", "ShiftRight", "MetaLeft", "MetaRight",
]);

interface DictationSession {
  id: number;
  configuredMode: DictationMode;
  trigger: "pointer" | "keyboard" | "click";
  interaction: "pending" | "ptt" | "toggle" | "auto_stop";
  phase: "starting" | "recording" | "stopping";
  startedAt: number;
  pointerId: number | null;
  startX: number;
  startY: number;
  cancelZone: boolean;
  hybridTimer: number;
  pendingRelease: null | "finish" | "cancel" | "short_tap_cancel" | "silent_cancel" | "lock_toggle";
}
let dictationSeq = 0;
let dictationSession: DictationSession | null = null;
let suppressNextDictateClick = false;
let skills: Skill[] = [];
let shortcut: Shortcut = { requested: "Ctrl+Alt+Space", effective: null, detail: { key: "shortcut.binding" } };
let updateSnapshot: UpdateSnapshot = {
  current_version: "0.1.1",
  install_kind: "other",
  capability: "notify_only",
  capability_reason: null,
  last_checked_at: null,
  state: { status: "idle" },
};
let dismissedUpdateKey: string | null = null;
let panel: SettingsPanel | undefined;
let bootstrapped = false;
let chosenSkill: Skill | undefined;
let referenceNames: string[] = [];
let pending = false;
let importingImage = false;
let popup: "attach" | "skills" | "dictation-mode" | null = null;
let frame = 0;
let lastStreamRender = 0;
let streamTimer = 0;
let draftTimer = 0;
let statusTimer = 0;
let pasteEvents = 0;
let attachmentMarkup = "";
let lastAnnouncement = "";

function currentProfile() {
  return settings.profiles.find((profile) => profile.id === settings.selected_profile);
}

function dictationHintText(): string {
  const combo = displayDictationShortcut(settings.audio.dictation_shortcut);
  switch (settings.audio.dictation_mode) {
    case "push_to_talk":
      return t("voice.dictate_hint_ptt", { shortcut: combo });
    case "hybrid":
      return t("voice.dictate_hint_hybrid", { shortcut: combo });
    case "auto_stop":
      return t("voice.dictate_hint_auto", { shortcut: combo });
    case "toggle":
    default:
      return t("voice.dictate_hint_toggle", { shortcut: combo });
  }
}

function updateDynamicHints() {
  required("#new-chat-button").title = t("app.new_chat_hint", { shortcut: primaryShortcut("N") });
  required("#stop").title = t("app.stop_hint", { shortcut: primaryShortcut(".") });
  const dictateBtn = required("#dictate-button");
  const hint = dictationHintText();
  dictateBtn.title = hint;
  dictateBtn.setAttribute("aria-label", hint);
  dictateBtn.dataset.dictationMode = settings.audio.dictation_mode;
  required("#voice-call-button").title = t("voice.call_hint", { shortcut: primaryShortcut("Shift+L") });
  renderUpdateChrome();
}

function renderUpdateChrome() {
  const settingsBtn = required("#settings-button");
  const banner = required("#update-banner");
  const bannerText = required("#update-banner-text");
  const cta = required<HTMLButtonElement>("#update-banner-cta");
  const st = updateSnapshot.state;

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
    banner.hidden = dismissedUpdateKey === key;
    bannerText.textContent = t("update.ready_short", { version: readyUpdate.version });
    cta.textContent = t("update.restart");
    cta.dataset.action = "update-restart";
    cta.dataset.id = readyUpdate.version;
  } else if (availableUpdate) {
    const key = `available:${availableUpdate.version}`;
    banner.hidden = dismissedUpdateKey === key;
    bannerText.textContent = t("update.available_short", { version: availableUpdate.version });
    cta.textContent = t("update.view");
    cta.dataset.action = "update-view";
    cta.dataset.id = availableUpdate.version;
  } else {
    banner.hidden = true;
  }
}

function applyUpdateState(snapshot: UpdateSnapshot) {
  updateSnapshot = snapshot;
  renderUpdateChrome();
  panel?.updateReleaseState(snapshot);
}

async function confirmRestartForUpdate(version: string) {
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
  await invoke("restart_for_update");
}

function setStatus(message = "", error = false, openVoiceSettings = false) {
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

function announce(text: string) {
  if (text === lastAnnouncement) return;
  lastAnnouncement = text;
  required("#answer-updates").textContent = text;
}

function setSkills(values: Skill[]) {
  skills = values;
  if (chosenSkill) {
    const updated = skills.find((entry) => entry.name === chosenSkill?.name && entry.enabled);
    if (!updated) {
      chosenSkill = undefined;
      referenceNames = [];
    } else {
      chosenSkill = updated;
      referenceNames = referenceNames.filter((name) => updated.references.includes(name));
    }
  }
  renderComposer();
  if (popup === "skills") renderSkillOptions();
}

function setSettings(value: Settings) {
  const changedLanguage = settings.language !== value.language;
  settings = value;
  if (changedLanguage) {
    setLanguage(settings.language);
    localizeMarkup(root);
    setStatus();
    lastAnnouncement = "";
    required("#answer-updates").textContent = "";
  }
  updateDynamicHints();
  renderComposer();
  if (popup === "dictation-mode") renderDictationModeOptions();
  if (changedLanguage || !session.turns.length) renderFeed(isFollowing(), changedLanguage);
}

function useSkill(skill: Skill) {
  chosenSkill = skill;
  referenceNames = [];
  renderComposer();
  renderSkillOptions();
  if (popup === "skills" && skill.references.length) {
    required<HTMLInputElement>("#skill-options [data-reference]").focus();
  } else {
    showPopup(null);
    question.focus();
  }
}

function renderShortcut() {
  const display = required("#shortcut");
  display.textContent = shortcut.effective ? displayShortcut(shortcut.effective) : t("app.open_launcher");
  display.classList.toggle("shortcut-bound", Boolean(shortcut.effective));
  display.title = messageText(shortcut.detail);
}

function updateNewChatButton() {
  const hasContent = Boolean(session.turns.length || question.value.trim() || session.attachments.length || chosenSkill);
  required<HTMLButtonElement>("#new-chat-button").disabled = !hasContent;
}

function renderComposer() {
  const active = Boolean(session.active_id);
  const profile = currentProfile();
  const hasDraftOrFiles = Boolean(question.value.trim() || session.attachments.length);
  const hasFishKey = settings.fish_audio_key_state !== "missing";
  const isInlinePtt = Boolean(dictationSession && (dictationSession.interaction === "ptt" || dictationSession.interaction === "pending"));
  const showVoiceCall = !active && Boolean(profile) && hasFishKey && !hasDraftOrFiles && (voice.mode === "idle" || isInlinePtt);
  const sendButton = required<HTMLButtonElement>("#send");
  const callButton = required<HTMLButtonElement>("#voice-call-button");
  const dictateButton = required<HTMLButtonElement>("#dictate-button");
  const sendLabel = required("#send-label");
  sendButton.hidden = active || showVoiceCall;
  callButton.hidden = !showVoiceCall;
  callButton.disabled = pending || importingImage || isInlinePtt;
  dictateButton.hidden = active;
  dictateButton.disabled = pending || importingImage || voice.mode === "call" || voice.phase === "transcribing";
  dictateButton.dataset.dictationMode = settings.audio.dictation_mode;
  required("#stop").hidden = !active;
  sendLabel.textContent = t(profile ? "app.send_short" : "app.connect_short");
  sendButton.setAttribute("aria-label", t(profile ? "app.send" : "app.connect"));
  required<HTMLButtonElement>("#attach-button").disabled = pending || importingImage;
  required<HTMLButtonElement>("#skill-button").disabled = pending;
  question.placeholder = t(session.turns.length ? "app.follow_up" : "app.ask");
  updateSend();
  updateNewChatButton();
  const modeWrap = required("#dictation-mode-wrap");
  modeWrap.hidden = !hasFishKey;
  if (hasFishKey) {
    const mode = settings.audio.dictation_mode;
    const modeBtn = required<HTMLButtonElement>("#dictation-mode-button");
    modeBtn.disabled = voice.mode !== "idle" || Boolean(dictationSession);
    required("#dictation-mode-icon").innerHTML = icon(dictationModeIcon(mode));
    required("#dictation-mode-label").textContent = dictationModeLabel(mode);
    modeBtn.title = dictationHintText();
  }
  const files = required("#attachments");
  const dockFiles = required("#voice-dock-attachments");
  const hasImage = session.attachments.some((file) => file.kind === "image");
  const chips = session.attachments.map((file) => file.preview ? `
    <div class="attachment">
      <button class="attachment-preview" type="button" data-action="preview-attachment" data-id="${escape(file.id)}" aria-label="${escape(t("app.preview_attachment", { name: file.name }))}">
        <img src="${escape(file.preview)}" alt=""><span>${escape(file.name)}</span>
      </button>
      <button class="mini" type="button" data-action="remove-attachment" data-id="${escape(file.id)}" aria-label="${escape(t("app.attachment_remove", { name: file.name }))}">${icon("x")}</button>
    </div>` : `
    <div class="attachment">
      ${icon("file-text")}
      <span>${escape(file.name)}</span>
      <button class="mini" type="button" data-action="remove-attachment" data-id="${escape(file.id)}" aria-label="${escape(t("app.attachment_remove", { name: file.name }))}">${icon("x")}</button>
    </div>`).join("");
  const markup = chips + (chosenSkill ? `<div class="attachment skill-chip">${icon("book-open")}
    <span>${escape(chosenSkill.name)}${referenceNames.length ? ` · ${t(referenceNames.length === 1 ? "app.ref_count_one" : "app.ref_count_many", { count: referenceNames.length })}` : ""}</span>
    <button class="mini" type="button" data-action="clear-skill" aria-label="${escape(t("app.skill_remove"))}">${icon("x")}</button></div>` : "");
  if (markup !== attachmentMarkup) {
    files.innerHTML = markup;
    dockFiles.innerHTML = markup;
    attachmentMarkup = markup;
  }
  const hasAttachments = Boolean(session.attachments.length || chosenSkill);
  files.hidden = !hasAttachments;
  dockFiles.hidden = !hasAttachments;
  const route = profile && searchRoute(profile, hasImage, settings.search_key_states);
  const available = route?.state === "hosted" || route?.state === "ready";
  const searchStatus = required("#search-availability");
  searchStatus.hidden = !available;
  searchStatus.title = available ? t("app.search_available_help", { provider: route.name }) : "";
  required("#search-availability-label").textContent = available ? t("app.search_available", { provider: route.name }) : "";
  required("#profile-picker").hidden = !settings.profiles.length;
  const modelSelect = required<HTMLSelectElement>("#profile");
  const items = settings.profiles;
  if (modelSelect.options.length !== items.length || [...modelSelect.options].some((option, index) =>
    option.value !== items[index].id || option.text !== items[index].name)) {
    modelSelect.replaceChildren(...items.map((item) => new Option(item.name, item.id)));
  }
  modelSelect.value = profile?.id ?? "";
  modelSelect.disabled = active;
  modelSelect.title = profile ? `${profile.name} · ${profile.model}` : "";
  required("#context-notice").hidden = !session.context_trimmed;
  renderShortcut();
  renderVoiceChrome();
}

function updateSend() {
  const active = Boolean(session.active_id);
  const profile = currentProfile();
  const hasDraftOrFiles = Boolean(question.value.trim() || session.attachments.length);
  const hasFishKey = settings.fish_audio_key_state !== "missing";
  const isInlinePtt = Boolean(dictationSession && (dictationSession.interaction === "ptt" || dictationSession.interaction === "pending"));
  const showVoiceCall = !active && Boolean(profile) && hasFishKey && !hasDraftOrFiles && (voice.mode === "idle" || isInlinePtt);
  const sendButton = required<HTMLButtonElement>("#send");
  const callButton = required<HTMLButtonElement>("#voice-call-button");
  sendButton.hidden = active || showVoiceCall;
  callButton.hidden = !showVoiceCall;
  callButton.disabled = pending || importingImage || isInlinePtt;
  sendButton.disabled = pending || importingImage || !hasDraftOrFiles || isInlinePtt;
}

function formatElapsed(ms: number): string {
  const secs = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

function syncDictationTimers(elapsedMs: number) {
  const text = formatElapsed(elapsedMs);
  const warn = elapsedMs >= 270_000;
  for (const id of ["#dictation-timer", "#ptt-timer"]) {
    const el = required(id);
    el.textContent = text;
    el.classList.toggle("warn-text", warn);
  }
}

function startDictationClock() {
  window.clearInterval(dictationTimer);
  dictationStartMs = Date.now();
  syncDictationTimers(0);
  dictationTimer = window.setInterval(() => {
    syncDictationTimers(Date.now() - dictationStartMs);
  }, 500);
}

function stopDictationClock() {
  window.clearInterval(dictationTimer);
  dictationTimer = 0;
}

function mountDictationVisualizer(canvasId: "#dictation-canvas" | "#ptt-canvas") {
  const canvas = required<HTMLCanvasElement>(canvasId);
  dictationVisualizer?.stop();
  const viz = new AudioVisualizer(canvas, "bars");
  dictationVisualizer = viz;
  viz.start();
}

function renderVoiceChrome() {
  const pill = required("#voice-pill");
  const pillText = required("#voice-pill-text");
  const dock = required("#voice-dock");
  const caption = required("#voice-caption");
  const dictationBar = required("#dictation-bar");
  const composerActions = required("#composer-actions");
  const composerTools = required("#composer-tools");
  const pttInline = required("#ptt-inline");
  const dictateBtn = required<HTMLButtonElement>("#dictate-button");
  const profilePicker = required("#profile-picker");
  const sendBtn = required<HTMLButtonElement>("#send");
  const callBtn = required<HTMLButtonElement>("#voice-call-button");

  const inCall = voice.mode === "call";
  const inTranscribing = voice.mode === "dictation" && voice.phase === "transcribing";
  const inlinePtt = !inCall && !inTranscribing && Boolean(
    dictationSession && (dictationSession.interaction === "ptt" || dictationSession.interaction === "pending"),
  );
  const inBarDictation = !inCall && !inlinePtt && (
    (voice.mode === "dictation" && voice.phase === "recording")
    || Boolean(dictationSession && (dictationSession.interaction === "toggle" || dictationSession.interaction === "auto_stop"))
  );
  const inAnyRecording = inlinePtt || inBarDictation;
  const inCancelZone = Boolean(inlinePtt && dictationSession?.cancelZone);

  composer.hidden = inCall;
  composer.classList.toggle("dictating", inAnyRecording && !inCancelZone);
  composer.classList.toggle("ptt-cancel-zone", inCancelZone);
  composer.classList.toggle("transcribing", inTranscribing);

  dock.hidden = !inCall;
  if (!inCall) {
    caption.hidden = true;
    caption.textContent = "";
    callVisualizer?.stop();
  }

  // Inline PTT keeps #dictate-button anchored under the cursor (zero layout jump / unbroken pointer capture)
  composerActions.hidden = inBarDictation || inTranscribing;
  composerTools.hidden = inlinePtt;
  pttInline.hidden = !inlinePtt;
  dictateBtn.classList.toggle("ptt-active", inlinePtt && !inCancelZone);
  dictateBtn.classList.toggle("ptt-cancel", inCancelZone);
  dictateBtn.setAttribute("aria-pressed", String(inAnyRecording));
  if (inlinePtt) {
    // Hide profile picker to the LEFT of #dictate-button while keeping right sibling width fixed -> zero cursor shift!
    profilePicker.hidden = true;
    sendBtn.disabled = true;
    callBtn.disabled = true;
    const pttHint = required("#ptt-hint");
    const pttDot = required("#ptt-dot");
    pttDot.classList.toggle("cancel", inCancelZone);
    if (inCancelZone) {
      pttHint.textContent = t("voice.ptt_cancel_zone");
      pttHint.classList.add("cancel-text");
    } else {
      pttHint.classList.remove("cancel-text");
      if (dictationSession?.interaction === "pending") {
        pttHint.textContent = t("voice.state_recording");
      } else if (dictationSession?.trigger === "pointer") {
        pttHint.textContent = t("voice.ptt_drag_hint");
      } else {
        pttHint.textContent = t("voice.ptt_key_hint", {
          shortcut: displayDictationShortcut(settings.audio.dictation_shortcut),
        });
      }
    }
  }

  dictationBar.hidden = !inBarDictation && !inTranscribing;
  dictationBar.classList.toggle("transcribing", inTranscribing);
  if (inBarDictation || inTranscribing) {
    required("#dictation-dot").hidden = inTranscribing;
    required("#dictation-spinner").hidden = !inTranscribing;
    required("#dictation-timer").hidden = inTranscribing;
    required("#dictation-canvas").hidden = inTranscribing;
    required("#dictation-done").hidden = inTranscribing;
    const barHint = required("#dictation-hint");
    if (inTranscribing) {
      barHint.hidden = false;
      barHint.textContent = t("voice.state_transcribing");
      barHint.classList.remove("warn-text");
    } else if (voice.dictation_mode === "auto_stop" || dictationSession?.interaction === "auto_stop") {
      barHint.hidden = false;
      const isFinishing = voice.status?.key === "voice.auto_stopping";
      barHint.textContent = voice.status ? messageText(voice.status) : t("voice.state_listening_auto");
      barHint.classList.toggle("warn-text", isFinishing);
    } else {
      barHint.hidden = true;
      barHint.textContent = "";
      barHint.classList.remove("warn-text");
    }
  }

  if (!inAnyRecording) {
    stopDictationClock();
    dictationVisualizer?.stop();
  }

  if (inCall) {
    pill.hidden = false;
    pill.dataset.phase = voice.phase;
    pillText.textContent = voice.muted
      ? t("voice.state_muted")
      : t("voice.call_live", { model: voice.model });

    const stateLabel = voice.status ? messageText(voice.status) : t("voice.state_listening");
    required("#voice-dock-state").textContent = stateLabel;
    required("#voice-dock-hint").textContent = voice.input_mode === "push_to_talk"
      ? t("voice.ptt_hint")
      : t("voice.handsfree_hint");

    const muteBtn = required<HTMLButtonElement>("#voice-mute-btn");
    muteBtn.setAttribute("aria-pressed", String(voice.muted));
    muteBtn.innerHTML = `${icon(voice.muted ? "mic-off" : "mic")}<span id="voice-mute-label">${escape(t(voice.muted ? "voice.unmute" : "voice.mute"))}</span>`;

    required("#voice-mode-auto").setAttribute("aria-pressed", String(voice.input_mode === "hands_free"));
    required("#voice-mode-ptt").setAttribute("aria-pressed", String(voice.input_mode === "push_to_talk"));

    const callPttBtn = required<HTMLButtonElement>("#voice-ptt-hold-btn");
    callPttBtn.hidden = voice.input_mode !== "push_to_talk" || voice.muted;
    callPttBtn.setAttribute("aria-pressed", String(voice.ptt_active));
    callPttBtn.classList.toggle("ptt-active", voice.ptt_active);
    required("#voice-ptt-hold-label").textContent = t(voice.ptt_active ? "voice.call_ptt_speaking" : "voice.call_ptt_hold");

    required("#voice-interrupt-btn").hidden = !["speaking", "thinking", "tool_running"].includes(voice.phase);
    dock.dataset.phase = voice.phase;
    dock.classList.toggle("ptt-held", voice.ptt_active);
  } else if (inAnyRecording) {
    pill.hidden = false;
    pill.dataset.phase = inCancelZone ? "muted" : "recording";
    pillText.textContent = inCancelZone
      ? t("voice.ptt_cancel_zone")
      : voice.status?.key === "voice.auto_stopping"
        ? t("voice.auto_stopping")
        : t("voice.state_recording");
  } else if (inTranscribing) {
    pill.hidden = false;
    pill.dataset.phase = "transcribing";
    pillText.textContent = t("voice.state_transcribing");
  } else {
    pill.hidden = true;
    delete pill.dataset.phase;
  }

  syncReadAloudButtons();
}

function syncReadAloudButtons() {
  for (const row of feed.querySelectorAll<HTMLElement>(".turn")) {
    const turnId = row.id.replace(/^turn-/, "");
    const listenBtn = row.querySelector<HTMLButtonElement>('[data-action="listen"]');
    const pauseBtn = row.querySelector<HTMLButtonElement>('[data-action="listen-pause"]');
    if (!listenBtn) continue;
    const isActive = voice.mode === "read_aloud" && voice.turn_id === turnId;
    if (!isActive) {
      listenBtn.setAttribute("aria-pressed", "false");
      listenBtn.removeAttribute("aria-busy");
      listenBtn.innerHTML = `${icon("volume-2")}<span>${escape(t("voice.listen"))}</span>`;
      if (pauseBtn) pauseBtn.hidden = true;
    } else if (voice.phase === "loading") {
      listenBtn.setAttribute("aria-pressed", "true");
      listenBtn.setAttribute("aria-busy", "true");
      listenBtn.innerHTML = `${icon("loader-circle")}<span>${escape(t("voice.loading"))}</span>`;
      if (pauseBtn) pauseBtn.hidden = true;
    } else {
      listenBtn.setAttribute("aria-pressed", "true");
      listenBtn.removeAttribute("aria-busy");
      listenBtn.innerHTML = `${icon("square")}<span>${escape(t("voice.stop_speaking"))}</span>`;
      if (pauseBtn) {
        const paused = voice.phase === "paused";
        pauseBtn.hidden = false;
        pauseBtn.setAttribute("aria-label", t(paused ? "voice.resume" : "voice.pause"));
        pauseBtn.title = t(paused ? "voice.resume" : "voice.pause");
        pauseBtn.innerHTML = icon(paused ? "play" : "pause");
      }
    }
  }
}

function applyVoiceEvent(ev: VoiceEvent) {
  if (ev.kind === "mic_test_ended") {
    panel?.onMicTestEnded(ev.error);
    return;
  }
  if (ev.kind === "live_caption") {
    const caption = required("#voice-caption");
    if (voice.mode !== "call") {
      caption.hidden = true;
      return;
    }
    caption.textContent = ev.text;
    caption.classList.toggle("final", ev.is_final);
    caption.hidden = !ev.text.trim();
    return;
  }
  if (ev.kind === "dictation_complete") {
    clearDictationSession();
    insertDictationText(ev.text, ev.auto_send);
    return;
  }
  if (ev.kind === "dictation_cancelled") {
    clearDictationSession();
    const msg = ev.reason ? messageText(ev.reason) : t("voice.dictate_cancelled");
    setStatus(msg);
    announce(msg);
    renderComposer();
    question.focus();
    return;
  }
  const prev = voice;
  voice = ev.snapshot;
  if (voice.mode !== "call" || voice.input_mode !== "push_to_talk") {
    spacePttHeld = false;
    callPointerPttId = null;
  }
  if (voice.mode === "idle" && dictationSession && dictationSession.phase !== "starting") {
    clearDictationSession();
  }
  if (voice.mode === "dictation" && voice.phase === "transcribing" && dictationSession) {
    clearDictationSession();
  }
  if (voice.error) {
    const isVoiceConfig = VOICE_ERROR_KEYS.has(voice.error.key);
    setStatus(messageText(voice.error), true, isVoiceConfig);
    announce(messageText(voice.error));
  } else if (prev.mode !== voice.mode || prev.phase !== voice.phase) {
    if (voice.mode === "idle" && prev.mode === "call") {
      announce(t("voice.call_ended"));
    } else if (voice.status) {
      announce(messageText(voice.status));
    }
  }
  renderComposer();
  if (
    prev.mode === "dictation"
    && voice.mode === "idle"
    && !document.querySelector("dialog[open]")
    && (document.activeElement === document.body
      || required("#dictation-bar").contains(document.activeElement))
  ) {
    question.focus();
  }
}

function insertDictationText(text: string, autoSend: boolean) {
  const clean = text.trim();
  if (!clean) return;
  const start = question.selectionStart ?? question.value.length;
  const end = question.selectionEnd ?? question.value.length;
  const before = question.value.slice(0, start);
  const after = question.value.slice(end);
  const needLead = before.length > 0 && !/\s$/.test(before);
  const needTrail = after.length > 0 && !/^\s/.test(after);
  const inserted = `${needLead ? " " : ""}${clean}${needTrail ? " " : ""}`;
  question.focus();
  question.setSelectionRange(start, end);
  let applied = false;
  try {
    applied = document.execCommand("insertText", false, inserted);
  } catch {
    applied = false;
  }
  if (!applied) {
    question.value = before + inserted + after;
    const cursor = start + inserted.length;
    question.setSelectionRange(cursor, cursor);
  }
  sizeQuestion();
  updateSend();
  updateNewChatButton();
  saveDraftSoon();
  announce(t("voice.dictate_done"));
  if (autoSend && currentProfile() && !session.active_id) {
    void submit();
  } else {
    setStatus(t("voice.dictate_done"));
    question.focus();
  }
}

function sizeQuestion() {
  question.style.height = "auto";
  question.style.height = `${question.scrollHeight}px`;
}

function saveDraftSoon() {
  window.clearTimeout(draftTimer);
  draftTimer = window.setTimeout(() => { void invoke("draft", { text: question.value }).catch(() => {}); }, 120);
}

function showPopup(which: typeof popup) {
  popup = which;
  required("#attach-menu").hidden = which !== "attach";
  required("#skills-menu").hidden = which !== "skills";
  required("#dictation-mode-menu").hidden = which !== "dictation-mode";
  required("#attach-button").setAttribute("aria-expanded", String(which === "attach"));
  required("#skill-button").setAttribute("aria-expanded", String(which === "skills"));
  required("#dictation-mode-button").setAttribute("aria-expanded", String(which === "dictation-mode"));
  if (which === "skills") renderSkillOptions();
  else if (which === "dictation-mode") renderDictationModeOptions();
  else positionPopup();
}

function positionPopup() {
  if (!popup) return;
  const trigger = required(
    popup === "attach"
      ? "#attach-button"
      : popup === "skills"
        ? "#skill-button"
        : "#dictation-mode-button",
  );
  const menu = required(
    popup === "attach"
      ? "#attach-menu"
      : popup === "skills"
        ? "#skills-menu"
        : "#dictation-mode-menu",
  );
  const anchor = trigger.getBoundingClientRect();
  const above = anchor.top - 14;
  const below = window.innerHeight - anchor.bottom - 14;
  const down = above < Math.min(menu.scrollHeight, 300) && below > above;
  menu.classList.toggle("below", down);
  menu.style.maxHeight = `${Math.max(1, Math.min(300, down ? below : above))}px`;
  const left = Math.max(8, Math.min(anchor.left, window.innerWidth - menu.offsetWidth - 8));
  menu.style.left = `${left - anchor.left}px`;
}

function renderDictationModeOptions() {
  const current = settings.audio.dictation_mode;
  const items: Array<{ id: DictationMode; titleKey: TextKey; descKey: TextKey }> = [
    { id: "toggle", titleKey: "voice.dictation_mode_toggle", descKey: "voice.dictation_mode_toggle_desc" },
    { id: "push_to_talk", titleKey: "voice.dictation_mode_ptt", descKey: "voice.dictation_mode_ptt_desc" },
    { id: "hybrid", titleKey: "voice.dictation_mode_hybrid", descKey: "voice.dictation_mode_hybrid_desc" },
    { id: "auto_stop", titleKey: "voice.dictation_mode_auto", descKey: "voice.dictation_mode_auto_desc" },
  ];
  required("#dictation-mode-menu").innerHTML = items.map((item) => {
    const selected = item.id === current;
    return `<button type="button" role="menuitemradio" aria-checked="${selected}" data-action="choose-dictation-mode" data-id="${item.id}" class="skill-option" aria-pressed="${selected}">
      <span class="skill-option-head"><span class="row">${icon(dictationModeIcon(item.id))}<strong>${escape(t(item.titleKey))}</strong></span>${selected ? icon("check") : ""}</span>
      <small>${escape(t(item.descKey))}</small>
    </button>`;
  }).join("");
  positionPopup();
}

function renderSkillOptions() {
  const filter = required<HTMLInputElement>("#filter-skills").value.trim().toLowerCase();
  const choices = skills.filter((skill) => skill.enabled && `${skill.name} ${skill.description}`.toLowerCase().includes(filter));
  const references = chosenSkill?.references ?? [];
  required("#skill-options").innerHTML = choices.map((skill) => {
    const selected = skill.name === chosenSkill?.name;
    return `<button type="button" data-action="choose-skill" data-id="${escape(skill.name)}" class="skill-option" aria-pressed="${selected}">
      <span class="skill-option-head"><strong>${escape(skill.name)}</strong>${selected ? icon("check") : ""}</span>
      <small>${escape(skill.description)}</small>
    </button>`;
  }).join("") + (references.length ? `
    <fieldset class="reference-list"><legend>${escape(t("app.include_refs"))}</legend>${references.map((name) =>
      `<label class="check"><input type="checkbox" data-reference="${escape(name)}" ${referenceNames.includes(name) ? "checked" : ""}> ${escape(name)}</label>`).join("")}</fieldset>` : "")
    + (!choices.length ? `<button type="button" data-action="manage-skills">${escape(t("app.skill_library_open"))}</button>` : "");
  positionPopup();
}

function showSettings(tab?: SettingsTab, profileId?: string) {
  showPopup(null);
  panel?.show(tab, profileId);
}

function setSession(next: Session, restoreDraft = false) {
  if (next.sequence < session.sequence) return;
  const previous = session.turns.at(-1);
  session = next;
  if (restoreDraft) {
    question.value = session.draft;
    sizeQuestion();
  }
  const last = session.turns.at(-1);
  if (last?.state === "complete" && (previous?.id !== last.id || previous.state !== "complete")) {
    announce(t("app.reply_ready"));
  } else {
    announce(last?.status ? messageText(last.status) : "");
  }
  renderFeed();
  renderComposer();
}

function scrollDistance() {
  return feed.scrollHeight - feed.scrollTop - feed.clientHeight;
}

function isFollowing() {
  return scrollDistance() < 44;
}

function updateLatestButton() {
  const latest = required("#latest");
  if (!session.turns.length) {
    latest.hidden = true;
    return;
  }
  const distance = scrollDistance();
  if (distance > 64) latest.hidden = false;
  else if (distance < 32) latest.hidden = true;
}

function revealLatest() {
  feed.scrollTop = feed.scrollHeight;
  required("#latest").hidden = true;
}

function makeCitation(turn: Turn, source: Citation) {
  const link = document.createElement("a");
  link.href = source.url;
  link.dataset.action = "citation";
  link.dataset.turn = turn.id;
  link.dataset.id = source.id;
  link.textContent = `[${source.id}]`;
  link.title = source.title;
  link.setAttribute("aria-label", t("app.source_link", { id: source.id, title: source.title }));
  link.className = "citation";
  return link;
}

function hasSelectionInside(node: Node): boolean {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return false;
  return selection.containsNode(node, true);
}

function renderBlockNode(token: Token, links: TokensList["links"], turn: Turn, withCitations: boolean): HTMLDivElement {
  const block = document.createElement("div");
  block.className = "md-block";
  const single = Object.assign([token], { links }) as TokensList;
  const html = markdownEngine.parser(single);
  block.innerHTML = DOMPurify.sanitize(html, {
    ALLOWED_TAGS: ALLOWED_MD_TAGS,
    ALLOWED_ATTR: [],
  });
  if (withCitations && turn.citations.length) {
    const sources = new Map(turn.citations.map((item) => [item.id, item]));
    const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
    const textNodes: Text[] = [];
    while (walker.nextNode()) textNodes.push(walker.currentNode as Text);
    for (const text of textNodes) {
      if (text.parentElement?.closest("pre, code")) continue;
      const matches = [...text.data.matchAll(/\[(S\d+)\]/g)].filter((match) => sources.has(match[1]));
      if (!matches.length) continue;
      const fragments = document.createDocumentFragment();
      let offset = 0;
      for (const match of matches) {
        fragments.append(text.data.slice(offset, match.index), makeCitation(turn, sources.get(match[1])!));
        offset = match.index! + match[0].length;
      }
      fragments.append(text.data.slice(offset));
      text.replaceWith(fragments);
    }
  }
  const fenceLang = token.type === "code" && typeof token.lang === "string"
    ? token.lang.trim().split(/\s+/)[0] ?? ""
    : "";
  for (const pre of block.querySelectorAll("pre")) {
    const wrapper = document.createElement("div");
    wrapper.className = "code-block";
    const head = document.createElement("div");
    head.className = "code-head";
    const lang = document.createElement("span");
    lang.className = "code-lang";
    lang.textContent = fenceLang;
    const button = document.createElement("button");
    button.type = "button";
    button.className = "quiet code-copy";
    button.dataset.action = "copy-code";
    button.setAttribute("aria-label", t("app.copy_code"));
    button.title = t("app.copy_code");
    button.innerHTML = `${icon("copy")}<span>${escape(t("app.copy"))}</span>`;
    head.append(lang, button);
    pre.tabIndex = 0;
    pre.setAttribute("aria-label", t("app.code_block"));
    pre.before(wrapper);
    wrapper.append(head, pre);
  }
  for (const table of block.querySelectorAll("table")) {
    const wrap = document.createElement("div");
    wrap.className = "table-wrap";
    wrap.tabIndex = 0;
    wrap.setAttribute("role", "region");
    wrap.setAttribute("aria-label", t("app.table_region"));
    table.before(wrap);
    wrap.append(table);
  }
  return block;
}

function syncAnswerBlocks(container: HTMLElement, turn: Turn, streaming: boolean, force = false) {
  const withCitations = !streaming && turn.citations.length > 0;
  let source = turn.answer;
  if (withCitations) {
    const chars = Array.from(turn.answer);
    const inline = turn.citations.filter((item) => item.end !== null)
      .sort((a, b) => b.end! - a.end!);
    for (const item of inline) {
      if (item.end! >= 0 && item.end! <= chars.length) {
        chars.splice(item.end!, 0, ` [${item.id}]`);
      }
    }
    source = chars.join("");
  }
  container.classList.toggle("streaming", streaming);
  if (!source) {
    blockCache.delete(container);
    container.replaceChildren();
    return;
  }
  const lexed = markdownEngine.lexer(source);
  const tokens = lexed.filter((token) => token.type !== "space");
  const prev = force ? [] : (blockCache.get(container) ?? []);
  if (force) container.replaceChildren();
  const next: RenderedBlock[] = [];
  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i];
    const existing = prev[i];
    const key = withCitations ? `final:${token.raw}` : token.raw;
    if (existing && existing.raw === key) {
      next.push(existing);
      continue;
    }
    if (streaming && existing && hasSelectionInside(existing.node)) {
      next.push(existing);
      continue;
    }
    const node = renderBlockNode(token, lexed.links, turn, withCitations);
    if (existing) existing.node.replaceWith(node);
    else container.append(node);
    next.push({ raw: key, node });
  }
  for (let i = tokens.length; i < prev.length; i += 1) {
    prev[i].node.remove();
  }
  blockCache.set(container, next);
}

function recoveryButtonMarkup(turn: Turn): string {
  const key = turn.status?.key;
  if (!key) return "";
  if (CONNECTION_ERROR_KEYS.has(key)) {
    return `<button type="button" class="quiet" data-action="recover-connection">${escape(t("app.edit_connection"))}</button>`;
  }
  if (TOOLS_ERROR_KEYS.has(key)) {
    return `<button type="button" class="quiet" data-action="recover-tools">${escape(t("app.open_tools"))}</button>`;
  }
  if (SKILL_ERROR_KEYS.has(key)) {
    return `<button type="button" class="quiet" data-action="recover-skills">${escape(t("app.open_skills"))}</button>`;
  }
  if (ROUTE_ERROR_KEYS.has(key)) {
    return `<button type="button" class="quiet" data-action="new">${escape(t("app.new_chat"))}</button>`;
  }
  return "";
}

function createTurnShell(turn: Turn): HTMLElement {
  const article = document.createElement("article");
  article.className = "turn";
  article.id = `turn-${turn.id}`;
  article.setAttribute("aria-labelledby", `question-${turn.id}`);
  article.innerHTML = `
    <div class="user-message">
      <div class="question-text" id="question-${escape(turn.id)}">${escape(turn.question)}</div>
      ${turn.attachments.length || turn.skill ? `<div class="sent-context">${turn.attachments.map((name) =>
        `<span>${icon("paperclip")}${escape(name)}</span>`).join("")}${turn.skill ?
          `<span${turn.skill_revision ? ` title="${escape(turn.skill_revision)}"` : ""}>${icon("book-open")}${escape(turn.skill)}</span>` : ""}</div>` : ""}
    </div>
    <div class="reply" role="group" aria-label="${escape(t("app.answer"))}">
      <div class="answer"></div>
      <div class="turn-feedback-slot"></div>
      <div class="sources-slot"></div>
      <div class="reply-actions"></div>
    </div>`;
  return article;
}

function patchTurn(article: HTMLElement, turn: Turn, last: boolean, relabel: boolean) {
  const prevState = article.dataset.state;
  if (!relabel && prevState === "complete" && turn.state === "complete") {
    const recovery = article.querySelector<HTMLElement>(".recovery-actions");
    if (recovery) recovery.hidden = !last;
    return;
  }
  article.dataset.state = turn.state;
  required(".reply", article).setAttribute("aria-label", t("app.answer"));

  const answer = required(".answer", article);
  syncAnswerBlocks(answer, turn, turn.state === "running", relabel);

  const feedbackSlot = required(".turn-feedback-slot", article);
  const failed = turn.state === "failed";
  const recoverable = failed || turn.state === "stopped";
  const feedbackMarkup = turn.status ? `<div class="turn-feedback${failed ? " failure" : ""}">
    <div class="turn-status"${turn.state === "running" && turn.status.key === "turn.waiting" && turn.answer ? " hidden" : ""}>
      ${failed ? icon("circle-alert") : turn.state === "running" ? '<span class="pulse" aria-hidden="true"></span>' : ""}
      <span>${escape(messageText(turn.status))}</span>
    </div>
    ${recoverable ? `<div class="recovery-actions"${last ? "" : " hidden"}>
      <button type="button" class="secondary" data-action="retry">${icon("rotate-ccw")}${escape(t("app.retry"))}</button>
      ${turn.search_service ? `<button type="button" class="quiet" data-action="retry-no-search">${escape(t("app.answer_without_search"))}</button>` : ""}
      ${recoveryButtonMarkup(turn)}
    </div>` : ""}
  </div>` : "";
  if (feedbackSlot.dataset.markup !== feedbackMarkup) {
    feedbackSlot.innerHTML = feedbackMarkup;
    feedbackSlot.dataset.markup = feedbackMarkup;
  }

  const sourcesSlot = required(".sources-slot", article);
  const sourcesKey = `${turn.search_service ?? ""}|${turn.citations.map((s) => `${s.id}:${s.title}:${s.url}`).join(";")}|${relabel ? Date.now() : ""}`;
  if (sourcesSlot.dataset.key !== sourcesKey) {
    const wasOpen = Boolean(sourcesSlot.querySelector("details.sources[open]"));
    sourcesSlot.innerHTML = turn.citations.length ? `<details class="sources"${wasOpen ? " open" : ""}><summary>
      ${escape(turn.search_service ? t("app.sources_from", { provider: turn.search_service }) : t("app.sources"))} (${turn.citations.length})
      </summary><ul class="source-list">
      ${turn.citations.map((source) =>
        `<li><a href="${escape(source.url)}" data-action="citation" data-turn="${escape(turn.id)}" data-id="${escape(source.id)}">
          <span>${escape(source.id)}</span> ${escape(source.title)}${icon("external-link")}</a></li>`).join("")}</ul></details>` : "";
    sourcesSlot.dataset.key = sourcesKey;
  }

  const actionsSlot = required(".reply-actions", article);
  const showCopy = Boolean(turn.answer && turn.state !== "running");
  const existingCopy = actionsSlot.querySelector<HTMLButtonElement>('[data-action="copy"]');
  if (showCopy && (!existingCopy || relabel)) {
    actionsSlot.innerHTML = `<button type="button" class="quiet" data-action="copy" data-id="${escape(turn.id)}">${icon("copy")}<span>${escape(t("app.copy"))}</span></button>
      <button type="button" class="quiet" data-action="listen" data-id="${escape(turn.id)}" aria-pressed="false">${icon("volume-2")}<span>${escape(t("voice.listen"))}</span></button>
      <button type="button" class="quiet listen-pause" data-action="listen-pause" data-id="${escape(turn.id)}" aria-label="${escape(t("voice.pause"))}" hidden>${icon("pause")}</button>`;
    syncReadAloudButtons();
  } else if (!showCopy && existingCopy) {
    actionsSlot.replaceChildren();
  }
}

function renderFeed(follow = isFollowing(), relabel = false) {
  const top = feed.scrollTop;
  const empty = session.turns.length === 0;
  const ready = Boolean(currentProfile());
  panelRoot.classList.toggle("ready", empty && (ready || !bootstrapped));
  required("#setup").hidden = !bootstrapped || !empty || ready;
  feedWrap.hidden = empty;
  if (empty) {
    feed.replaceChildren();
    required("#latest").hidden = true;
    return;
  }
  const ids = new Set(session.turns.map((turn) => `turn-${turn.id}`));
  for (const row of [...feed.children]) if (!ids.has(row.id)) row.remove();
  for (const turn of session.turns) {
    let row = document.getElementById(`turn-${turn.id}`);
    const last = turn === session.turns.at(-1);
    if (!row) {
      row = createTurnShell(turn);
      feed.append(row);
    }
    patchTurn(row, turn, last, relabel);
  }
  if (follow) revealLatest();
  else {
    feed.scrollTop = top;
    updateLatestButton();
  }
}

function flushStream() {
  frame = 0;
  lastStreamRender = performance.now();
  const follow = isFollowing();
  const turn = session.turns.at(-1);
  if (turn?.state !== "running") return;
  const row = document.getElementById(`turn-${turn.id}`);
  const answer = row?.querySelector<HTMLElement>(".answer");
  if (answer) syncAnswerBlocks(answer, turn, true);
  const status = row?.querySelector<HTMLElement>(".turn-status");
  if (status && turn.status?.key === "turn.waiting" && turn.answer) status.hidden = true;
  if (follow) revealLatest();
  else updateLatestButton();
}

function scheduleFeed() {
  if (frame || streamTimer) return;
  const elapsed = performance.now() - lastStreamRender;
  if (elapsed >= 60) {
    frame = requestAnimationFrame(flushStream);
  } else {
    streamTimer = window.setTimeout(() => {
      streamTimer = 0;
      frame = requestAnimationFrame(flushStream);
    }, 60 - elapsed);
  }
}

function onEvent(event: Event) {
  if (event.kind === "snapshot") {
    window.clearTimeout(streamTimer);
    streamTimer = 0;
    setSession(event.snapshot);
    return;
  }
  if (event.sequence <= session.sequence || session.active_id !== event.id) return;
  const turn = session.turns.at(-1);
  if (!turn) return;
  session.sequence = event.sequence;
  turn.answer += event.text;
  scheduleFeed();
}

async function task(action: () => Promise<void>) {
  try {
    setStatus();
    await action();
  } catch (error) {
    const key = errorKey(error);
    setStatus(errorText(error), true, VOICE_ERROR_KEYS.has(key));
  }
}

function clearDictationSession() {
  if (!dictationSession) return;
  window.clearTimeout(dictationSession.hybridTimer);
  if (dictationSession.pointerId !== null) {
    try {
      const btn = required("#dictate-button");
      if (btn.hasPointerCapture(dictationSession.pointerId)) {
        btn.releasePointerCapture(dictationSession.pointerId);
      }
    } catch {
      // Ignore synthetic or already-released captures
    }
  }
  dictationSession = null;
}

type PendingDictationRelease = NonNullable<DictationSession["pendingRelease"]>;

function isCancelRelease(kind: PendingDictationRelease | null): boolean {
  return kind === "cancel" || kind === "silent_cancel" || kind === "short_tap_cancel";
}

function queuePendingDictationAction(
  cur: DictationSession,
  next: PendingDictationRelease,
): boolean {
  // Sticky cancel: once any cancel is queued during `starting`, nothing can downgrade or overwrite it.
  if (isCancelRelease(cur.pendingRelease)) return false;
  // Terminal finish cannot be downgraded to lock_toggle, but can be upgraded to cancel.
  if (cur.pendingRelease === "finish" && (next === "lock_toggle" || next === "finish")) {
    return false;
  }
  cur.pendingRelease = next;
  return true;
}

function isCallSpacePttTarget(target: EventTarget | null): boolean {
  return !(target instanceof HTMLElement
    && target.closest("input, textarea, select, [contenteditable]"));
}

function lockHybridToToggle() {
  const cur = dictationSession;
  if (!cur || cur.interaction !== "pending") return;
  if (cur.phase === "starting" && !queuePendingDictationAction(cur, "lock_toggle")) {
    return;
  }
  window.clearTimeout(cur.hybridTimer);
  cur.hybridTimer = 0;
  if (cur.pointerId !== null) {
    try {
      const btn = required("#dictate-button");
      if (btn.hasPointerCapture(cur.pointerId)) btn.releasePointerCapture(cur.pointerId);
    } catch {
      // Ignore
    }
    cur.pointerId = null;
  }
  cur.interaction = "toggle";
  cur.cancelZone = false;
  renderComposer();
  mountDictationVisualizer("#dictation-canvas");
  if (cur.phase === "recording") required("#dictation-done").focus();
}

async function beginDictationSession(
  trigger: "pointer" | "keyboard" | "click",
  configuredMode: DictationMode,
  pointer: { pointerId: number; x: number; y: number } | null,
) {
  if (settings.fish_audio_key_state === "missing") {
    showSettings("voice");
    return;
  }
  if (dictationSession || voice.mode !== "idle" || session.active_id || pending || importingImage) return;
  showPopup(null);

  const interaction: DictationSession["interaction"] = configuredMode === "push_to_talk"
    ? (trigger === "click" ? "toggle" : "ptt")
    : configuredMode === "hybrid"
      ? (trigger === "click" ? "toggle" : "pending")
      : configuredMode === "auto_stop"
        ? "auto_stop"
        : "toggle";

  const backendMode: DictationMode = interaction === "auto_stop"
    ? "auto_stop"
    : interaction === "ptt"
      ? "push_to_talk"
      : interaction === "pending"
        ? "hybrid"
        : "toggle";

  const cur: DictationSession = {
    id: ++dictationSeq,
    configuredMode,
    trigger,
    interaction,
    phase: "starting",
    startedAt: performance.now(),
    pointerId: pointer?.pointerId ?? null,
    startX: pointer?.x ?? 0,
    startY: pointer?.y ?? 0,
    cancelZone: false,
    hybridTimer: 0,
    pendingRelease: null,
  };
  dictationSession = cur;

  if (interaction === "pending") {
    cur.hybridTimer = window.setTimeout(() => {
      if (dictationSession?.id !== cur.id || cur.interaction !== "pending") return;
      cur.interaction = "ptt";
      renderComposer();
    }, HYBRID_HOLD_THRESHOLD_MS);
  }

  startDictationClock();
  renderComposer();
  mountDictationVisualizer(interaction === "ptt" || interaction === "pending" ? "#ptt-canvas" : "#dictation-canvas");

  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (frame) => dictationVisualizer?.pushFrame(frame);

  try {
    voice = await invoke<VoiceSnapshot>("start_dictation", { onLevel: channel, mode: backendMode });
  } catch (error) {
    if (dictationSession?.id === cur.id) clearDictationSession();
    stopDictationClock();
    dictationVisualizer?.stop();
    renderComposer();
    throw error;
  }

  if (dictationSession?.id !== cur.id) {
    // Session was invalidated externally while starting — make sure mic never stays hot
    if (voice.mode === "dictation") {
      void invoke("stop_dictation", { cancel: true, postRollMs: 0, silent: true }).catch(() => {});
    }
    return;
  }

  if (voice.mode !== "dictation" || voice.phase !== "recording") {
    // Backend cancelled or ended dictation before recording began (e.g. on_panel_hidden / immediate failure)
    clearDictationSession();
    stopDictationClock();
    dictationVisualizer?.stop();
    renderComposer();
    return;
  }

  cur.phase = "recording";
  const pendingAction = cur.pendingRelease;
  cur.pendingRelease = null;
  if (pendingAction === "finish" || pendingAction === "cancel" || pendingAction === "short_tap_cancel" || pendingAction === "silent_cancel") {
    await releaseDictationSession(pendingAction);
    return;
  }
  if (pendingAction === "lock_toggle") {
    cur.interaction = "toggle";
    renderComposer();
    required("#dictation-done").focus();
    return;
  }

  renderComposer();
  if (cur.interaction === "toggle" || cur.interaction === "auto_stop") {
    required("#dictation-done").focus();
  }
}

async function releaseDictationSession(
  kind: "finish" | "cancel" | "short_tap_cancel" | "silent_cancel",
) {
  const cur = dictationSession;
  if (!cur) {
    if (voice.mode === "dictation") {
      await finishDictationFlow(kind !== "finish", 0, kind === "silent_cancel" || kind === "short_tap_cancel");
    }
    return;
  }
  window.clearTimeout(cur.hybridTimer);
  cur.hybridTimer = 0;

  if (cur.phase === "starting") {
    queuePendingDictationAction(cur, kind);
    return;
  }
  if (cur.phase === "stopping") return;
  cur.phase = "stopping";

  const usePostRoll = kind === "finish" && cur.interaction === "ptt" ? PTT_POST_ROLL_MS : 0;
  const isCancel = kind !== "finish";
  const isSilent = kind === "silent_cancel" || kind === "short_tap_cancel";
  clearDictationSession();

  await finishDictationFlow(isCancel, usePostRoll, isSilent);
  if (kind === "short_tap_cancel") {
    const tip = t("voice.ptt_hold_tip", {
      shortcut: displayDictationShortcut(settings.audio.dictation_shortcut),
    });
    setStatus(tip);
    announce(tip);
  } else if (kind === "cancel") {
    setStatus(t("voice.dictate_cancelled"));
    announce(t("voice.dictate_cancelled"));
  }
}

async function finishDictationFlow(cancel: boolean, postRollMs = 0, silent = false) {
  clearDictationSession();
  stopDictationClock();
  dictationVisualizer?.stop();
  const result = await invoke<DictationResult>("stop_dictation", { cancel, postRollMs, silent });
  if (!result.cancelled && result.text) {
    insertDictationText(result.text, result.auto_send);
  } else {
    renderComposer();
    question.focus();
  }
}

async function selectDictationModeQuick(mode: DictationMode) {
  showPopup(null);
  if (settings.audio.dictation_mode === mode) {
    question.focus();
    return;
  }
  const nextAudio = { ...settings.audio, dictation_mode: mode };
  const updated = await invoke<Settings>("save_audio_settings", { settings: nextAudio });
  setSettings(updated);
  panel?.update(updated, skills, shortcut);
  const msg = t("voice.dictation_mode_saved", { mode: dictationModeLabel(mode) });
  setStatus(msg);
  announce(msg);
  question.focus();
}

async function startVoiceCallFlow() {
  if (startingVoiceCall) return;
  const profile = currentProfile();
  if (!profile) {
    showSettings("connections");
    return;
  }
  if (settings.fish_audio_key_state === "missing") {
    showSettings("voice");
    return;
  }
  startingVoiceCall = true;
  showPopup(null);
  const canvas = required<HTMLCanvasElement>("#voice-call-canvas");
  callVisualizer?.stop();
  const viz = new AudioVisualizer(canvas, "bars");
  callVisualizer = viz;
  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (frame) => viz.pushFrame(frame);
  try {
    voice = await invoke<VoiceSnapshot>("start_voice_call", { profileId: profile.id, onLevel: channel });
    if (voice.mode === "call") {
      viz.start();
      renderComposer();
      const focusTarget = voice.input_mode === "push_to_talk" && !voice.muted
        ? "#voice-ptt-hold-btn"
        : "#voice-mute-btn";
      required(focusTarget).focus();
    } else {
      viz.stop();
      renderComposer();
    }
  } catch (error) {
    viz.stop();
    renderComposer();
    throw error;
  } finally {
    startingVoiceCall = false;
  }
}

async function toggleReadAloud(turnId: string) {
  if (voice.mode === "read_aloud" && voice.turn_id === turnId) {
    voice = await invoke<VoiceSnapshot>("stop_speech");
    renderVoiceChrome();
    return;
  }
  if (settings.fish_audio_key_state === "missing") {
    setStatus(t("error.fish_key_missing"), true, true);
    return;
  }
  const channel = new Channel<ArrayBuffer>();
  voice = await invoke<VoiceSnapshot>("speak_turn", { turnId, onLevel: channel });
  renderVoiceChrome();
}

function flashCopied(button: HTMLElement) {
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

async function openAttachmentPreview(id: string) {
  const item = session.attachments.find((file) => file.id === id);
  if (!item) return;
  const buffer = await invoke<ArrayBuffer>("get_attachment_image", { id });
  const bytes = new Uint8Array(buffer);
  const mime = bytes.length >= 2 && bytes[0] === 0x89 && bytes[1] === 0x50 ? "image/png" : "image/jpeg";
  const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
  const trigger = document.activeElement;
  const uid = ++lightboxId;
  const dialog = document.createElement("dialog");
  dialog.className = "lightbox";
  dialog.setAttribute("aria-labelledby", `lightbox-title-${uid}`);
  dialog.innerHTML = `
    <div class="lightbox-shell">
      <div class="lightbox-head">
        <h2 id="lightbox-title-${uid}">${escape(item.name)} <span class="muted">· ${escape(formatBytes(item.bytes))}</span></h2>
        <button type="button" class="icon-button" value="close" data-lightbox="close" aria-label="${escape(t("app.close"))}" title="${escape(t("app.close"))}">${icon("x")}</button>
      </div>
      <div class="lightbox-body">
        <img src="${url}" alt="${escape(item.name)}">
      </div>
    </div>`;
  document.body.append(dialog);
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog || (event.target as HTMLElement).closest('[data-lightbox="close"]')) {
      dialog.close();
    }
  });
  dialog.addEventListener("close", () => {
    URL.revokeObjectURL(url);
    dialog.remove();
    if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus();
  }, { once: true });
  dialog.showModal();
  required('[data-lightbox="close"]', dialog).focus();
}

async function submit() {
  if (pending || importingImage || session.active_id) return;
  if (!question.value.trim() && !session.attachments.length) { question.focus(); return; }
  const profile = currentProfile();
  if (!profile) { showSettings("connections"); return; }
  const sentQuestion = question.value;
  const sentSkill = chosenSkill;
  pending = true;
  renderComposer();
  showPopup(null);
  window.clearTimeout(draftTimer);
  await task(async () => {
    const snapshot = await invoke<Session>("ask", { input: {
      profile_id: profile.id, question: sentQuestion,
      skill: chosenSkill?.name ?? null, references: referenceNames,
    } });
    if (question.value === sentQuestion) question.value = "";
    else saveDraftSoon();
    if (chosenSkill === sentSkill) {
      chosenSkill = undefined;
      referenceNames = [];
    }
    sizeQuestion();
    setSession(snapshot);
    revealLatest();
  });
  pending = false;
  renderComposer();
  if (document.activeElement === document.body || document.activeElement === required("#send")) question.focus();
}

async function newChat(confirmed = false) {
  const hasTurns = session.turns.length > 0;
  const hasDraft = Boolean(question.value.trim() || session.attachments.length || chosenSkill);
  if (!hasTurns && !hasDraft) return;
  if (!confirmed) {
    const detail = hasTurns ? t("app.change_chat_detail") : t("app.clear_draft_detail");
    const accepted = await confirmAction(t("app.new_chat_title"), detail, t("app.new_chat"));
    if (!accepted) return;
  }
  window.clearTimeout(draftTimer);
  chosenSkill = undefined;
  referenceNames = [];
  showPopup(null);
  setSession(await invoke<Session>("new_chat"), true);
  question.focus();
}

async function click(action: string, element: HTMLElement) {
  const id = element.dataset.id;
  if (action === "settings") showSettings();
  if (action === "update-view") {
    showPopup(null);
    panel?.showUpdates();
  }
  if (action === "update-restart" && id) {
    await confirmRestartForUpdate(id);
  }
  if (action === "dismiss-update") {
    const st = updateSnapshot.state;
    if (st.status === "ready_to_restart") dismissedUpdateKey = `ready:${st.update.version}`;
    else if (st.status === "available") dismissedUpdateKey = `available:${st.update.version}`;
    renderUpdateChrome();
  }
  if (action === "manage-skills" || action === "recover-skills") showSettings("skills");
  if (action === "recover-connection") showSettings("connections", session.profile_id ?? settings.selected_profile);
  if (action === "recover-tools") showSettings("tools");
  if (action === "open-voice-settings") { setStatus(); showSettings("voice"); }
  if (action === "dictate-start") {
    if (suppressNextDictateClick) {
      suppressNextDictateClick = false;
      return;
    }
    if (dictationSession?.interaction === "toggle" || dictationSession?.interaction === "auto_stop"
      || (voice.mode === "dictation" && voice.phase === "recording")) {
      await releaseDictationSession("finish");
    } else {
      await beginDictationSession("click", settings.audio.dictation_mode, null);
    }
  }
  if (action === "dictate-stop") await releaseDictationSession("finish");
  if (action === "dictate-cancel") await releaseDictationSession("cancel");
  if (action === "dictation-mode-menu") {
    showPopup(popup === "dictation-mode" ? null : "dictation-mode");
    if (popup === "dictation-mode") {
      const checked = document.querySelector<HTMLButtonElement>('#dictation-mode-menu [aria-checked="true"]')
        ?? document.querySelector<HTMLButtonElement>("#dictation-mode-menu button");
      checked?.focus();
    }
  }
  if (action === "choose-dictation-mode" && (id === "toggle" || id === "push_to_talk" || id === "hybrid" || id === "auto_stop")) {
    await selectDictationModeQuick(id as DictationMode);
  }
  if (action === "voice-start") await startVoiceCallFlow();
  if (action === "voice-end") {
    voice = await invoke<VoiceSnapshot>("stop_voice_call");
    renderComposer();
    question.focus();
  }
  if (action === "voice-mute") {
    voice = await invoke<VoiceSnapshot>("set_voice_mute", { muted: !voice.muted });
    renderVoiceChrome();
  }
  if (action === "voice-input-mode" && (id === "hands_free" || id === "push_to_talk")) {
    const nextMode = id as VoiceInputMode;
    if (nextMode !== "push_to_talk") {
      spacePttHeld = false;
      callPointerPttId = null;
    }
    const caption = required("#voice-caption");
    caption.hidden = true;
    caption.textContent = "";
    voice = await invoke<VoiceSnapshot>("set_call_input_mode", { mode: nextMode });
    renderVoiceChrome();
  }
  if (action === "voice-interrupt") {
    voice = await invoke<VoiceSnapshot>("interrupt_voice");
    renderVoiceChrome();
  }
  if (action === "listen" && id) await toggleReadAloud(id);
  if (action === "listen-pause") {
    voice = await invoke<VoiceSnapshot>("toggle_speech_pause");
    renderVoiceChrome();
  }
  if (action === "dismiss-alert") setStatus();
  if (action === "new") await newChat();
  if (action === "hide") await invoke("hide_panel");
  if (action === "attach-menu") {
    showPopup(popup === "attach" ? null : "attach");
    if (popup === "attach") required<HTMLButtonElement>("#attach-menu button").focus();
  }
  if (action === "skills-menu") {
    const filter = required<HTMLInputElement>("#filter-skills");
    if (popup !== "skills") filter.value = "";
    showPopup(popup === "skills" ? null : "skills");
    if (popup === "skills") filter.focus();
  }
  if (action === "attach-file" || action === "paste-image" || action === "paste-text") {
    showPopup(null);
    const command = { "attach-file": "attach_file", "paste-image": "clipboard_image", "paste-text": "clipboard_text" }[action];
    setSession(await invoke<Session>(command));
    question.focus();
  }
  if (action === "preview-attachment" && id) {
    await openAttachmentPreview(id);
  }
  if (action === "remove-attachment") {
    setSession(await invoke<Session>("remove_attachment", { id }));
    question.focus();
  }
  if (action === "clear-skill") {
    chosenSkill = undefined;
    referenceNames = [];
    renderComposer();
    question.focus();
  }
  if (action === "choose-skill") {
    const skill = skills.find((entry) => entry.name === id && entry.enabled);
    if (skill) useSkill(skill);
  }
  if (action === "latest") {
    feed.focus({ preventScroll: true });
    revealLatest();
  }
  if (action === "stop") {
    setSession(await invoke<Session>("stop"));
    if (document.activeElement === document.body || document.activeElement === element) question.focus();
  }
  if (action === "retry" || action === "retry-no-search") {
    setSession(await invoke<Session>("retry", { withoutSearch: action === "retry-no-search" }));
    revealLatest();
    if (document.activeElement === document.body || document.activeElement === element) question.focus();
  }
  if (action === "copy" || action === "copy-code") {
    const value = action === "copy" ? session.turns.find((turn) => turn.id === id)?.answer
      : element.closest(".code-block")?.querySelector("code")?.textContent;
    if (value) {
      await invoke("copy_text", { value });
      flashCopied(element);
    }
  }
  if (action === "citation") await invoke("open_citation", { turnId: element.dataset.turn, id });
}

root.addEventListener("click", (event) => {
  const button = (event.target as HTMLElement).closest<HTMLElement>("[data-action]");
  if (button?.dataset.action) {
    event.preventDefault();
    void task(() => click(button.dataset.action!, button));
  } else if (popup && !(event.target as HTMLElement).closest(".popover")) showPopup(null);
});

root.addEventListener("change", (event) => {
  const input = event.target as HTMLInputElement | HTMLSelectElement;
  if (input.id === "profile") {
    void task(async () => {
      if (session.turns.length && !await confirmAction(t("app.change_chat"), t("app.change_chat_detail"), t("app.new_chat"))) {
        renderComposer();
        return;
      }
      await invoke("select_profile", { id: input.value });
      settings = { ...settings, selected_profile: input.value };
      panel?.update(settings, skills, shortcut);
      if (session.turns.length) await newChat(true);
      renderComposer();
    });
  }
  if (input instanceof HTMLInputElement && input.dataset.reference) {
    referenceNames = input.checked ? [...referenceNames, input.dataset.reference] : referenceNames.filter((name) => name !== input.dataset.reference);
    renderComposer();
  }
});

composer.addEventListener("submit", (event) => { event.preventDefault(); void submit(); });
question.addEventListener("input", () => {
  sizeQuestion();
  updateSend();
  updateNewChatButton();
  saveDraftSoon();
});
window.addEventListener("resize", () => { sizeQuestion(); positionPopup(); });
document.addEventListener("focusin", (event) => {
  if (!popup || !(event.target instanceof Element)) return;
  const trigger = required(
    popup === "attach"
      ? "#attach-button"
      : popup === "skills"
        ? "#skill-button"
        : "#dictation-mode-button",
  );
  if (!trigger.parentElement?.contains(event.target)) showPopup(null);
});

const dictateBtnEl = required<HTMLButtonElement>("#dictate-button");
dictateBtnEl.addEventListener("pointerdown", (event) => {
  if (event.button !== 0 || dictateBtnEl.disabled) return;
  const mode = settings.audio.dictation_mode;
  if (mode !== "push_to_talk" && mode !== "hybrid") return;
  event.preventDefault();
  suppressNextDictateClick = true;
  if (settings.fish_audio_key_state === "missing") {
    window.setTimeout(() => { suppressNextDictateClick = false; }, 0);
    showSettings("voice");
    return;
  }
  if (dictationSession?.interaction === "toggle" || dictationSession?.interaction === "auto_stop") {
    window.setTimeout(() => { suppressNextDictateClick = false; }, 0);
    void task(() => releaseDictationSession("finish"));
    return;
  }
  try { dictateBtnEl.setPointerCapture(event.pointerId); } catch { /* ignore */ }
  void task(() => beginDictationSession("pointer", mode, {
    pointerId: event.pointerId,
    x: event.clientX,
    y: event.clientY,
  }));
});

window.addEventListener("pointermove", (event) => {
  const cur = dictationSession;
  if (!cur || cur.trigger !== "pointer" || cur.pointerId !== event.pointerId) return;
  if (cur.phase === "starting" && cur.pendingRelease !== null && cur.pendingRelease !== "lock_toggle") return;
  const dist = Math.hypot(event.clientX - cur.startX, event.clientY - cur.startY);
  if (cur.interaction === "pending" && dist >= PTT_CANCEL_DISTANCE_PX) {
    window.clearTimeout(cur.hybridTimer);
    cur.hybridTimer = 0;
    cur.interaction = "ptt";
    cur.cancelZone = true;
    renderVoiceChrome();
    return;
  }
  if (cur.interaction !== "ptt") return;
  if (!cur.cancelZone && dist >= PTT_CANCEL_DISTANCE_PX) {
    cur.cancelZone = true;
    renderVoiceChrome();
  } else if (cur.cancelZone && dist <= PTT_CANCEL_HYSTERESIS_PX) {
    cur.cancelZone = false;
    renderVoiceChrome();
  }
});

window.addEventListener("pointerup", (event) => {
  if (callPointerPttId === event.pointerId) {
    callPointerPttId = null;
    if (!spacePttHeld) {
      void invoke<VoiceSnapshot>("voice_ptt_release").then((snap) => { voice = snap; renderVoiceChrome(); }).catch(() => {});
    }
  }
  const cur = dictationSession;
  if (!cur || cur.trigger !== "pointer" || cur.pointerId !== event.pointerId) return;
  const heldMs = performance.now() - cur.startedAt;
  if (cur.interaction === "pending") {
    lockHybridToToggle();
  } else if (cur.interaction === "ptt") {
    if (cur.cancelZone) void task(() => releaseDictationSession("cancel"));
    else if (heldMs < PTT_MIN_HOLD_MS) void task(() => releaseDictationSession("short_tap_cancel"));
    else void task(() => releaseDictationSession("finish"));
  }
  window.setTimeout(() => { suppressNextDictateClick = false; }, 0);
});

window.addEventListener("pointercancel", (event) => {
  if (callPointerPttId === event.pointerId) {
    callPointerPttId = null;
    if (!spacePttHeld) {
      void invoke<VoiceSnapshot>("voice_ptt_release").then((snap) => { voice = snap; renderVoiceChrome(); }).catch(() => {});
    }
  }
  const cur = dictationSession;
  if (!cur || cur.trigger !== "pointer" || cur.pointerId !== event.pointerId) return;
  void task(() => releaseDictationSession("cancel"));
  window.setTimeout(() => { suppressNextDictateClick = false; }, 0);
});

const callPttHoldBtn = required<HTMLButtonElement>("#voice-ptt-hold-btn");
callPttHoldBtn.addEventListener("pointerdown", (event) => {
  if (event.button !== 0 || voice.mode !== "call" || voice.input_mode !== "push_to_talk" || voice.muted) return;
  event.preventDefault();
  callPointerPttId = event.pointerId;
  try { callPttHoldBtn.setPointerCapture(event.pointerId); } catch { /* ignore */ }
  if (!spacePttHeld) {
    void invoke<VoiceSnapshot>("voice_ptt_press").then((snap) => { voice = snap; renderVoiceChrome(); }).catch(() => {});
  }
});

function matchesDictationKeyDown(event: KeyboardEvent, activeShortcut: DictationShortcut): boolean {
  switch (activeShortcut) {
    case "primary_shift_v":
      return (event.metaKey || event.ctrlKey) && event.shiftKey && !event.altKey
        && (event.code === "KeyV" || event.key.toLowerCase() === "v");
    case "ctrl_space":
      return event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && event.code === "Space";
    case "alt_space":
      return event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey && event.code === "Space";
    case "right_ctrl":
      return event.code === "ControlRight" && !event.altKey && !event.metaKey && !event.shiftKey;
    case "f8":
      return event.code === "F8" && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey;
  }
}

function matchesDictationKeyUp(event: KeyboardEvent, activeShortcut: DictationShortcut): boolean {
  switch (activeShortcut) {
    case "primary_shift_v":
      return event.code === "KeyV" || event.key.toLowerCase() === "v"
        || event.code === "ControlLeft" || event.code === "ControlRight"
        || event.code === "MetaLeft" || event.code === "MetaRight"
        || event.code === "ShiftLeft" || event.code === "ShiftRight";
    case "ctrl_space":
      return event.code === "Space" || event.code === "ControlLeft" || event.code === "ControlRight";
    case "alt_space":
      return event.code === "Space" || event.code === "AltLeft" || event.code === "AltRight";
    case "right_ctrl":
      return event.code === "ControlRight";
    case "f8":
      return event.code === "F8";
  }
}

function isOtherEditable(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target === question) return false;
  return Boolean(target.closest("input, textarea, [contenteditable]"));
}

function isImageFile(file: File): boolean {
  return file.type.startsWith("image/") || /\.(png|jpe?g|webp)$/i.test(file.name);
}

function errorKey(error: unknown): string {
  return error && typeof error === "object" && "key" in error
    ? String((error as { key?: unknown }).key)
    : "";
}

async function importPastedImage(file?: File, quietIfEmpty = false) {
  if (importingImage) return;
  importingImage = true;
  renderComposer();
  try {
    let snapshot: Session | null = null;
    if (file) {
      if (file.size > 16 * 1024 * 1024) throw new Error(t("error.source_image_size"));
      const bytes = new Uint8Array(await file.arrayBuffer());
      if (bytes.byteLength > 0) {
        try {
          snapshot = await invoke<Session>("attach_image", bytes);
        } catch (error) {
          if (errorKey(error) !== "error.image_decode") throw error;
        }
      }
    }
    if (!snapshot) {
      snapshot = await invoke<Session>("clipboard_image");
    }
    setStatus();
    setSession(snapshot);
    if (!document.querySelector("dialog[open]")) question.focus();
  } catch (error) {
    if (!quietIfEmpty || errorKey(error) !== "error.clipboard_image") {
      setStatus(errorText(error), true);
    }
  } finally {
    importingImage = false;
    renderComposer();
  }
}

document.addEventListener("paste", (event) => {
  if (!event.isTrusted || document.querySelector("dialog[open]") || isOtherEditable(event.target)) return;
  pasteEvents += 1;
  const clipboard = event.clipboardData;
  const file = Array.from(clipboard?.files ?? []).find(isImageFile)
    ?? Array.from(clipboard?.items ?? [])
      .map((item) => item.kind === "file" ? item.getAsFile() : null)
      .find((candidate): candidate is File => Boolean(candidate && isImageFile(candidate)))
    ?? undefined;
  const types = Array.from(clipboard?.types ?? []);
  const hasImageType = types.some((kind) => kind.startsWith("image/"));
  const hasImageUri = types.includes("text/uri-list")
    && /\.(png|jpe?g|webp)(\r?\n|$)/i.test(clipboard?.getData("text/uri-list") ?? "");
  const hasPlainText = Boolean(clipboard?.getData("text/plain"));
  if (!file && !hasImageType && !hasImageUri && hasPlainText) {
    // Let native text paste run when focused in the composer.
    return;
  }
  event.preventDefault();
  void importPastedImage(file, !file && !hasImageType && !hasImageUri && event.target !== question);
});
required("#filter-skills").addEventListener("input", renderSkillOptions);
feed.addEventListener("scroll", updateLatestButton);

document.addEventListener("keydown", (event) => {
  if (event.isComposing) return;
  const openDialogs = document.querySelectorAll("dialog[open]");
  if (openDialogs.length) {
    if (
      openDialogs.length === 1 && settingsDialog.open && !panel?.isRecordingShortcut()
      && (event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey
      && !event.repeat && event.key === ","
    ) {
      event.preventDefault();
      void panel?.requestClose();
    }
    return;
  }
  if (
    dictationSession
    && dictationSession.trigger === "keyboard"
    && settings.audio.dictation_shortcut === "right_ctrl"
    && (dictationSession.interaction === "ptt" || dictationSession.interaction === "pending")
    && !MODIFIER_CODES.has(event.code)
    && event.key !== "Escape"
  ) {
    // User pressed Right Ctrl + another key (e.g. Right Ctrl+C) — abort PTT silently and allow the shortcut
    void releaseDictationSession("silent_cancel");
  }
  if (event.key === "Escape") {
    event.preventDefault();
    if (event.repeat) return;
    if (popup) {
      const trigger = required(
        popup === "attach"
          ? "#attach-button"
          : popup === "skills"
            ? "#skill-button"
            : "#dictation-mode-button",
      );
      showPopup(null);
      trigger.focus();
    } else if (dictationSession || voice.mode === "dictation") {
      void task(() => releaseDictationSession("cancel"));
    } else if (voice.mode === "read_aloud") {
      void task(async () => {
        voice = await invoke<VoiceSnapshot>("stop_speech");
        renderVoiceChrome();
      });
    } else if (voice.mode === "call") {
      if (["speaking", "thinking", "tool_running"].includes(voice.phase)) {
        void task(async () => {
          voice = await invoke<VoiceSnapshot>("interrupt_voice");
          renderVoiceChrome();
        });
      } else {
        void task(async () => {
          voice = await invoke<VoiceSnapshot>("stop_voice_call");
          renderComposer();
          question.focus();
        });
      }
    } else {
      void task(async () => { await invoke("hide_panel"); });
    }
  }
  if (
    matchesDictationKeyDown(event, settings.audio.dictation_shortcut)
    && !isOtherEditable(event.target)
  ) {
    event.preventDefault();
    if (event.repeat) return;
    if (
      dictationSession?.interaction === "toggle"
      || dictationSession?.interaction === "auto_stop"
      || (voice.mode === "dictation" && voice.phase === "recording" && !dictationSession)
    ) {
      void task(() => releaseDictationSession("finish"));
    } else if (voice.mode === "idle" && !dictationSession && !session.active_id) {
      void task(() => beginDictationSession("keyboard", settings.audio.dictation_mode, null));
    }
    return;
  }
  if ((event.metaKey || event.ctrlKey) && event.shiftKey && !event.altKey && event.key.toLowerCase() === "l") {
    event.preventDefault();
    if (event.repeat) return;
    if (voice.mode === "call") {
      void task(async () => {
        voice = await invoke<VoiceSnapshot>("stop_voice_call");
        renderComposer();
        question.focus();
      });
    } else if (voice.mode === "idle" && !session.active_id) {
      void task(() => startVoiceCallFlow());
    }
    return;
  }
  if ((event.metaKey || event.ctrlKey) && event.shiftKey && !event.altKey && event.key.toLowerCase() === "m" && voice.mode === "call") {
    event.preventDefault();
    if (event.repeat) return;
    void task(async () => {
      voice = await invoke<VoiceSnapshot>("set_voice_mute", { muted: !voice.muted });
      renderVoiceChrome();
    });
    return;
  }
  if (
    event.code === "Space" && !event.ctrlKey && !event.metaKey && !event.altKey
    && voice.mode === "call" && voice.input_mode === "push_to_talk"
    && isCallSpacePttTarget(event.target)
  ) {
    event.preventDefault();
    spacePttConsumed = true;
    if (event.repeat) return;
    if (!spacePttHeld && !voice.muted) {
      spacePttHeld = true;
      if (callPointerPttId === null) {
        void invoke<VoiceSnapshot>("voice_ptt_press").then((snap) => { voice = snap; renderVoiceChrome(); }).catch(() => {});
      }
    }
    return;
  }
  if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "n") {
    event.preventDefault();
    if (!event.repeat) void task(() => newChat());
    return;
  }
  if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key === ",") {
    event.preventDefault();
    if (!event.repeat) showSettings();
    return;
  }
  if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key === "." && (session.active_id || voice.mode === "read_aloud" || voice.mode === "call")) {
    event.preventDefault();
    if (event.repeat) return;
    if (voice.mode === "read_aloud") {
      void task(async () => {
        voice = await invoke<VoiceSnapshot>("stop_speech");
        renderVoiceChrome();
      });
    } else if (voice.mode === "call") {
      void task(async () => {
        voice = await invoke<VoiceSnapshot>("interrupt_voice");
        renderVoiceChrome();
      });
    } else {
      void task(async () => {
        setSession(await invoke<Session>("stop"));
        question.focus();
      });
    }
    return;
  }
  if (event.key === "Enter" && !event.shiftKey && event.target === question) {
    event.preventDefault();
    if (dictationSession || voice.mode === "dictation") {
      if (voice.phase === "recording" || dictationSession) {
        void task(() => releaseDictationSession("finish"));
      }
      return;
    }
    if (session.active_id) setStatus(t("error.turn_active"));
    else void submit();
  }
  if (popup && (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Home" || event.key === "End" || event.key === "Enter")) {
    const box = required(
      popup === "attach"
        ? "#attach-menu"
        : popup === "skills"
          ? "#skills-menu"
          : "#dictation-mode-menu",
    );
    if (!(event.target instanceof HTMLElement) || !box.contains(event.target)) return;
    if (event.key === "Enter" && popup === "skills" && event.target instanceof HTMLInputElement && event.target.type === "checkbox") {
      event.preventDefault();
      showPopup(null);
      question.focus();
      return;
    }
    if (event.key === "Enter") return;
    const selector = popup === "attach"
      ? '[role="menuitem"]'
      : popup === "dictation-mode"
        ? '[role="menuitemradio"]'
        : 'button, input[data-reference]';
    const items = [...box.querySelectorAll<HTMLElement>(selector)];
    if (!items.length) return;
    if (event.key === "Home" || event.key === "End") {
      if (event.target.id === "filter-skills") return;
      event.preventDefault();
      (event.key === "Home" ? items[0] : items[items.length - 1])?.focus();
      return;
    }
    const current = items.findIndex((item) => item === event.target);
    if (current < 0 && event.target.id !== "filter-skills") return;
    event.preventDefault();
    if (popup === "attach" || popup === "dictation-mode") {
      const next = event.key === "ArrowDown"
        ? (current + 1) % items.length
        : (current - 1 + items.length) % items.length;
      items[next]?.focus();
    } else {
      const next = event.key === "ArrowDown" ? current + 1 : current < 0 ? items.length - 1 : current - 1;
      (items[next] ?? required("#filter-skills")).focus();
    }
  }
  if (
    !event.defaultPrevented
    && !event.repeat
    && (event.ctrlKey || event.metaKey)
    && !event.shiftKey
    && !event.altKey
    && event.key.toLowerCase() === "v"
    && !isOtherEditable(event.target)
  ) {
    const before = pasteEvents;
    const text = question.value;
    const inComposer = document.activeElement === question;
    window.setTimeout(() => {
      // WebKitGTK frequently omits the DOM paste event for image-only clipboards or non-input focus.
      if (pasteEvents === before && question.value === text && !document.querySelector("dialog[open]")) {
        void importPastedImage(undefined, !inComposer);
      }
    }, 70);
  }
});

document.addEventListener("keyup", (event) => {
  if (event.code === "Space" && (spacePttHeld || spacePttConsumed)) {
    event.preventDefault();
    spacePttConsumed = false;
    if (spacePttHeld) {
      spacePttHeld = false;
      if (callPointerPttId === null) {
        void invoke<VoiceSnapshot>("voice_ptt_release").then((snap) => { voice = snap; renderVoiceChrome(); }).catch(() => {});
      }
    }
  }
  const cur = dictationSession;
  if (cur && cur.trigger === "keyboard" && matchesDictationKeyUp(event, settings.audio.dictation_shortcut)) {
    const heldMs = performance.now() - cur.startedAt;
    if (cur.interaction === "pending") {
      lockHybridToToggle();
    } else if (cur.interaction === "ptt") {
      if (heldMs < PTT_MIN_HOLD_MS) void task(() => releaseDictationSession("short_tap_cancel"));
      else void task(() => releaseDictationSession("finish"));
    }
  }
});

window.addEventListener("blur", () => {
  spacePttConsumed = false;
  if (spacePttHeld || callPointerPttId !== null) {
    spacePttHeld = false;
    callPointerPttId = null;
    void invoke<VoiceSnapshot>("voice_ptt_release").then((snap) => { voice = snap; renderVoiceChrome(); }).catch(() => {});
  }
  const cur = dictationSession;
  if (cur && (cur.interaction === "ptt" || cur.interaction === "pending")) {
    const heldMs = performance.now() - cur.startedAt;
    if (cur.cancelZone || heldMs < 450) {
      void task(() => releaseDictationSession("cancel"));
    } else {
      void task(() => releaseDictationSession("finish"));
    }
  }
});

function setDropActive(active: boolean) {
  panelRoot.classList.toggle("drop-active", active);
  required("#drop-overlay").hidden = !active;
}

async function initialize() {
  updateDynamicHints();
  if (!isTauri()) {
    bootstrapped = true;
    panelRoot.classList.remove("initializing");
    renderFeed();
    renderComposer();
    setStatus(t("app.resolve_in_desktop"));
    return;
  }
  await listen<Event>("assistant-event", ({ payload }) => onEvent(payload));
  await listen<VoiceEvent>("voice-event", ({ payload }) => applyVoiceEvent(payload));
  await listen<UpdateSnapshot>("update-state", ({ payload }) => applyUpdateState(payload));
  await listen("open-settings-updates", () => {
    showPopup(null);
    panel?.showUpdates();
  });
  await listen("request-update-restart", () => {
    if (updateSnapshot.state.status === "ready_to_restart") {
      void task(() => confirmRestartForUpdate(updateSnapshot.state.status === "ready_to_restart"
        ? updateSnapshot.state.update.version
        : ""));
    }
  });
  await listen<Shortcut>("shortcut-status", ({ payload }) => {
    shortcut = payload;
    renderShortcut();
    panel?.updateShortcut(payload);
  });
  await listen("panel-revealed", () => {
    if (!settingsDialog.open) question.focus();
    void invoke<Session>("get_session").then((value) => setSession(value)).catch(() => {});
  });
  await getCurrentWebview().onDragDropEvent((event) => {
    const payload = event.payload;
    if (document.querySelector("dialog[open]")) {
      setDropActive(false);
      return;
    }
    if (payload.type === "enter" || payload.type === "over") {
      setDropActive(true);
    } else if (payload.type === "leave") {
      setDropActive(false);
    } else if (payload.type === "drop") {
      setDropActive(false);
      if (payload.paths.length) {
        void task(async () => {
          setSession(await invoke<Session>("attach_paths", { paths: payload.paths }));
          question.focus();
        });
      }
    }
  });
  const data = await invoke<Bootstrap>("bootstrap");
  session = data.session.sequence >= session.sequence ? data.session : session;
  settings = data.settings;
  setLanguage(settings.language);
  localizeMarkup(root);
  updateDynamicHints();
  skills = data.skills;
  shortcut = data.shortcut;
  updateSnapshot = data.update;
  voice = data.voice;
  panel = new SettingsPanel(
    settingsDialog,
    settings,
    skills,
    shortcut,
    updateSnapshot,
    setSettings,
    setSkills,
    useSkill,
    applyUpdateState,
    renderSanitizedNotes,
    confirmRestartForUpdate,
  );
  renderUpdateChrome();
  question.value = session.draft;
  bootstrapped = true;
  panelRoot.classList.remove("initializing");
  renderFeed();
  renderComposer();
  sizeQuestion();
  if (!currentProfile() && !session.turns.length && !session.draft.trim() && !session.attachments.length) {
    required("#setup button.primary").focus();
  } else {
    question.focus();
  }
}

void initialize().catch((error) => {
  bootstrapped = true;
  panelRoot.classList.remove("initializing");
  renderFeed();
  renderComposer();
  setStatus(errorText(error), true);
});
