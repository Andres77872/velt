import { dictationModeLabel, displayDictationShortcut } from "../lib/dom";
import { t } from "../lib/i18n";
import type {
  DictationMode, Profile, PromptCommand, Session, Settings, Shortcut, Skill, UpdateSnapshot, VoiceSnapshot,
} from "../types";

export const CONNECTION_ERROR_KEYS = new Set([
  "error.key_required", "error.http_auth", "error.vault_locked", "error.credential_access",
  "error.http_not_found", "error.http_parameters", "error.context_size", "error.vision_required",
  "error.api_base", "error.api_base_https", "error.api_base_parts",
  "error.dialect", "error.workspace",
]);
export const TOOLS_ERROR_KEYS = new Set(["error.search_key", "error.provider_search_empty"]);
export const SKILL_ERROR_KEYS = new Set(["error.skill_disabled", "error.retry_skill", "error.retry_skill_deleted"]);
export const COMMAND_ERROR_KEYS = new Set([
  "error.retry_command_deleted", "error.retry_command_disabled", "error.command_missing",
]);
export const ROUTE_ERROR_KEYS = new Set(["error.connection_changed", "error.turn_route", "error.turn_count"]);
export const VOICE_ERROR_KEYS = new Set([
  "error.fish_key_missing", "error.mic_permission", "error.mic_missing",
  "error.audio_device", "error.audio_unavailable", "error.voice_id_invalid",
  "error.voice_not_found",
]);

export type PopupKind = "attach" | "skills" | "dictation-mode" | "command" | null;

export interface DictationSession {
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

export type PendingDictationRelease = NonNullable<DictationSession["pendingRelease"]>;

export interface AppState {
  session: Session;
  settings: Settings;
  voice: VoiceSnapshot;
  skills: Skill[];
  commands: PromptCommand[];
  shortcut: Shortcut;
  updateSnapshot: UpdateSnapshot;
  dismissedUpdateKey: string | null;
  bootstrapped: boolean;
  chosenSkill: Skill | undefined;
  referenceNames: string[];
  pending: boolean;
  /** An image or a long pasted text is being attached: the question waits for it. */
  importingPaste: boolean;
  popup: PopupKind;
  pasteEvents: number;
  startingVoiceCall: boolean;
  spacePttHeld: boolean;
  spacePttConsumed: boolean;
  callPointerPttId: number | null;
  dictationSeq: number;
  dictationSession: DictationSession | null;
  suppressNextDictateClick: boolean;
  /** The window is the one-row quick-entry launcher (ui/shell/launcher.ts). */
  launcher: boolean;
  /** Timestamp of the most recent panel reveal, used to ignore leaked global shortcut keydowns. */
  lastRevealedAt: number;
  /** Skill chosen most recently in this run, offered as a suggestion on the ready screen. */
  recentSkill: string | null;
  /** Clipboard type check (never its contents); the offer hides after an attach until `change` moves. */
  clipboard: { image: boolean; text: boolean; change: number; usedChange: number | null };
}

export const appState: AppState = {
  session: {
    sequence: 0,
    profile_id: null,
    draft: "",
    attachments: [],
    turns: [],
    active_id: null,
    context_trimmed: false,
    previous_chat: null,
  },
  settings: {
    language: "en",
    profiles: [],
    selected_profile: "",
    search_key_states: { brave: "missing", serper: "missing", exa: "missing", tavily: "missing" },
    shortcut: "Ctrl+Shift+Space",
    call_shortcut: "Ctrl+Alt+Space",
    disabled_skills: [],
    updates: { auto_check: true, skipped_version: null, last_checked_at: null },
    audio: {
      tts_model: "s3-pro",
      tts_latency: "balanced",
      voice_id: "",
      voice_name: "",
      tts_speed: 1.0,
      drama_temperature: 0.7,
      drama_top_p: 0.7,
      expressive_cues: false,
      stt_language: null,
      dictation_mode: "toggle",
      dictation_shortcut: "disabled",
      dictation_silence_ms: 1800,
      dictation_sounds: true,
      auto_send_dictation: false,
      voice_input_mode: "hands_free",
      echo_cancellation: true,
      barge_in: true,
      stop_mic_on_hide: true,
      input_device: null,
      output_device: null,
    },
    fish_audio_key_state: "missing",
    follow_ups: false,
    always_on_top: false,
    hide_on_blur: true,
    appearance: "system",
    text_size: "standard",
    hold_answer_start: false,
    notify_when_hidden: false,
  },
  voice: {
    mode: "idle",
    phase: "idle",
    model: "s3-pro",
    input_mode: "hands_free",
    dictation_mode: "toggle",
    turn_id: null,
    mic_active: false,
    muted: false,
    ptt_active: false,
    status: null,
    error: null,
  },
  skills: [],
  commands: [],
  shortcut: {
    requested: "Ctrl+Shift+Space", effective: null, detail: { key: "shortcut.binding" },
    call: { requested: "Ctrl+Alt+Space", effective: null, detail: { key: "shortcut.binding" } },
  },
  updateSnapshot: {
    current_version: "0.1.1",
    install_kind: "other",
    capability: "notify_only",
    capability_reason: null,
    last_checked_at: null,
    state: { status: "idle" },
  },
  dismissedUpdateKey: null,
  bootstrapped: false,
  chosenSkill: undefined,
  referenceNames: [],
  pending: false,
  importingPaste: false,
  popup: null,
  pasteEvents: 0,
  startingVoiceCall: false,
  spacePttHeld: false,
  spacePttConsumed: false,
  callPointerPttId: null,
  dictationSeq: 0,
  dictationSession: null,
  suppressNextDictateClick: false,
  launcher: false,
  lastRevealedAt: 0,
  recentSkill: null,
  clipboard: { image: false, text: false, change: 0, usedChange: null },
};

/** Whether the clipboard offer chip should show: an image is present and wasn't just attached. */
export function clipboardOffer(): boolean {
  const { image, change, usedChange } = appState.clipboard;
  return image && usedChange !== change;
}

export function currentProfile(): Profile | undefined {
  return appState.settings.profiles.find((profile) => profile.id === appState.settings.selected_profile);
}

export function isInlinePttActive(): boolean {
  const cur = appState.dictationSession;
  return Boolean(cur && (cur.interaction === "ptt" || cur.interaction === "pending"));
}

export function dictationHintText(): string {
  if (appState.settings.audio.dictation_shortcut === "disabled") {
    return t("voice.button_hint", { mode: dictationModeLabel(appState.settings.audio.dictation_mode) });
  }
  const combo = displayDictationShortcut(appState.settings.audio.dictation_shortcut);
  switch (appState.settings.audio.dictation_mode) {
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
