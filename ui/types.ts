import type { Language, Message } from "./lib/i18n";

export type Provider = "open_ai" | "anthropic" | "open_router" | "compatible";
export type Dialect = "responses" | "messages" | "chat_completions";
export type Auth = "bearer" | "header" | "none";
export type KeyState = "saved" | "session" | "missing";

export function supportsHostedSearch(provider: Provider) {
  return provider === "open_ai" || provider === "anthropic";
}

export const searchProviders = {
  brave: "Brave Search",
  serper: "Serper.dev",
  exa: "Exa",
  tavily: "Tavily",
} as const;
export type SearchProvider = keyof typeof searchProviders;

/** A capability is missing when the provider doesn't say whether the model has it. */
export interface CatalogModel extends Partial<Pick<Capabilities, "vision" | "functions" | "hosted_search">> {
  id: string;
  name: string;
}

export interface Capabilities {
  vision: boolean;
  functions: boolean;
  hosted_search: boolean;
  vision_search: boolean;
  vision_functions: boolean;
}

export interface Profile {
  id: string;
  name: string;
  provider: Provider;
  dialect: Dialect;
  model: string;
  base_url: string;
  auth: Auth;
  key_header: string;
  workspace_id: string;
  stream: boolean;
  capabilities: Capabilities;
  tools: { web_search: boolean; search_provider?: SearchProvider | null };
  key_state: KeyState;
}

export function needsKey(profile: Profile): boolean {
  return profile.auth !== "none" && profile.key_state === "missing";
}

export function searchRoute(profile: Profile, hasImage: boolean, keys: Settings["search_key_states"]) {
  const { capabilities, tools } = profile;
  const hosted = !tools.search_provider && supportsHostedSearch(profile.provider) && capabilities.hosted_search
    && (!hasImage || capabilities.vision_search);
  const provider = tools.search_provider ?? "brave";
  const name = hosted ? (profile.provider === "anthropic" ? "Anthropic" : "OpenAI") : searchProviders[provider];
  if (!tools.web_search || (hasImage && !capabilities.vision)) return { name, state: "off" } as const;
  if (hosted) return { name, state: "hosted" } as const;
  if (!capabilities.functions || (hasImage && !capabilities.vision_functions)) return { name, state: "functions" } as const;
  return { name, state: keys[provider] === "missing" ? "key" : "ready" } as const;
}

export interface UpdateSettings {
  auto_check: boolean;
  skipped_version?: string | null;
  last_checked_at?: number | null;
}

export type InstallKind =
  | "linux_app_image"
  | "linux_deb"
  | "linux_quick_install"
  | "linux_portable"
  | "mac_os_app"
  | "windows_nsis"
  | "windows_quick_install"
  | "windows_portable"
  | "development"
  | "other";

export type UpdateCapability = "self_update" | "notify_only" | "dev_disabled";

export interface AvailableUpdate {
  version: string;
  pub_date?: string | null;
  notes: string;
  release_url: string;
  skipped: boolean;
  manual_command?: string | null;
}

export type UpdateStatus =
  | { status: "idle" }
  | { status: "checking" }
  | { status: "up_to_date" }
  | { status: "available"; update: AvailableUpdate }
  | { status: "downloading"; update: AvailableUpdate; downloaded_bytes: number; total_bytes?: number | null }
  | { status: "installing"; update: AvailableUpdate }
  | { status: "ready_to_restart"; update: AvailableUpdate }
  | { status: "error"; message: Message; retryable: boolean; fallback_update?: AvailableUpdate | null };

export interface UpdateSnapshot {
  current_version: string;
  install_kind: InstallKind;
  capability: UpdateCapability;
  capability_reason?: Message | null;
  last_checked_at?: number | null;
  state: UpdateStatus;
}

export type FishTtsModel = "s3-pro" | "drama-3" | "s3-pro-free";
export type FishLatency = "balanced" | "low" | "normal";
export type VoiceInputMode = "hands_free" | "push_to_talk";
export type DictationMode = "toggle" | "push_to_talk" | "hybrid" | "auto_stop";
export type DictationShortcut = "disabled" | "primary_shift_space" | "primary_shift_v" | "ctrl_space" | "alt_space" | "right_ctrl" | "f8";

export interface AudioSettings {
  tts_model: FishTtsModel;
  tts_latency: FishLatency;
  voice_id: string;
  voice_name: string;
  tts_speed: number;
  drama_temperature: number;
  drama_top_p: number;
  expressive_cues: boolean;
  stt_language?: string | null;
  dictation_mode: DictationMode;
  dictation_shortcut: DictationShortcut;
  dictation_silence_ms: number;
  dictation_sounds: boolean;
  auto_send_dictation: boolean;
  call_engine?: "cascade" | "live3";
  voice_input_mode: VoiceInputMode;
  echo_cancellation: boolean;
  barge_in: boolean;
  stop_mic_on_hide: boolean;
  input_device?: string | null;
  output_device?: string | null;
}

export interface FishVoiceSummary {
  id: string;
  title: string;
  description: string;
  languages: string[];
  licensed: boolean;
}

export interface VoiceCatalogPage {
  items: FishVoiceSummary[];
  total: number;
  page: number;
  has_more: boolean;
}

export interface AudioDeviceInfo {
  id: string;
  name: string;
  is_default: boolean;
}

export interface AudioDevices {
  inputs: AudioDeviceInfo[];
  outputs: AudioDeviceInfo[];
  permission_denied: boolean;
}

export type VoiceMode = "idle" | "dictation" | "read_aloud" | "call";
export type VoicePhase =
  | "idle"
  | "connecting"
  | "recording"
  | "listening"
  | "transcribing"
  | "thinking"
  | "tool_running"
  | "loading"
  | "speaking"
  | "paused"
  | "muted"
  | "error";

export interface VoiceSnapshot {
  mode: VoiceMode;
  phase: VoicePhase;
  model: FishTtsModel;
  call_engine?: AudioSettings["call_engine"];
  input_mode: VoiceInputMode;
  dictation_mode: DictationMode;
  turn_id: string | null;
  mic_active: boolean;
  muted: boolean;
  ptt_active: boolean;
  status: Message | null;
  error: Message | null;
}

export type VoiceEvent =
  | { kind: "state"; snapshot: VoiceSnapshot }
  | { kind: "live_caption"; text: string; is_final: boolean }
  | { kind: "dictation_complete"; text: string; auto_send: boolean }
  | { kind: "dictation_cancelled"; reason: Message | null }
  | { kind: "mic_test_ended"; error: Message | null };

export interface DictationResult {
  text: string;
  auto_send: boolean;
  cancelled: boolean;
}

export interface Settings {
  language: Language;
  profiles: Profile[];
  selected_profile: string;
  search_key_states: Record<SearchProvider, KeyState>;
  shortcut: string;
  call_shortcut: string;
  disabled_skills: string[];
  updates: UpdateSettings;
  audio: AudioSettings;
  fish_audio_key_state: KeyState;
  follow_ups?: boolean;
  always_on_top?: boolean;
  /** Hide an empty panel when focus moves to another app. */
  hide_on_blur: boolean;
  appearance?: Appearance;
  text_size: TextSize;
  hold_answer_start: boolean;
  notify_when_hidden: boolean;
}

export type Appearance = "system" | "light" | "dark";
export type TextSize = "standard" | "large" | "larger";

export interface ClipboardProbe {
  image: boolean;
  text: boolean;
  change: number;
}

export interface Skill {
  name: string;
  description: string;
  revision: string;
  references: string[];
  enabled: boolean;
}

export type SkillFile = Skill & { markdown: string };

export interface Shortcut extends ShortcutBinding {
  call: ShortcutBinding;
}

export interface ShortcutBinding {
  requested: string;
  effective: string | null;
  detail: Message;
}

/** Target of a desktop reveal. The call action always starts or focuses, never toggles off. */
export type Opening = "quick" | "panel" | "focus" | "call";

export interface Citation {
  id: string;
  title: string;
  url: string;
  end: number | null;
  snippet?: string | null;
}

export interface Step {
  key: string;
  label: Message;
  detail?: string | null;
  started_ms: number;
  ended_ms?: number | null;
}

export interface Attachment {
  id: string;
  name: string;
  kind: "image" | "text";
  /** Text pasted by the user: it is part of the question, so a `#` command works on it. */
  pasted: boolean;
  bytes: number;
  preview: string | null;
  scaled_to: [number, number] | null;
}

export type CommandWebSearch = "off" | "inherit";
export type ContextMode = "isolated" | "thread";
export type CommandOrigin = "builtin" | "custom";

export interface PromptCommand {
  id: string;
  origin: CommandOrigin;
  modified: boolean;
  slug: string;
  description: string;
  argument_hint: string;
  icon: string;
  aliases: string[];
  prompt: string;
  requires_input: boolean;
  web_search: CommandWebSearch;
  context_mode: ContextMode;
  profile_id: string | null;
  enabled: boolean;
  use_count: number;
  last_used_ms: number | null;
}

export interface SaveCommandInput {
  id?: string | null;
  slug: string;
  description: string;
  argument_hint: string;
  icon?: string | null;
  aliases: string[];
  prompt: string;
  requires_input: boolean;
  web_search: CommandWebSearch;
  context_mode: ContextMode;
  profile_id: string | null;
  enabled: boolean;
}

export interface ImportCommandsSummary {
  added: number;
  updated_overrides: number;
  skipped: number;
}

export interface ImportCommandsResult {
  commands: PromptCommand[];
  summary: ImportCommandsSummary;
}

export interface TurnCommand {
  id: string;
  slug: string;
  icon: string;
  isolated: boolean;
  profile_name?: string | null;
}

export interface Turn {
  id: string;
  alternative: boolean;
  profile_id: string;
  question: string;
  answer: string;
  citations: Citation[];
  attachments: string[];
  skill: string | null;
  skill_revision: string | null;
  command?: TurnCommand | null;
  state: "running" | "complete" | "failed" | "stopped";
  status: Message | null;
  search_service?: string | null;
  steps?: Step[];
  follow_ups?: string[];
  voice_mode?: boolean;
  spoken_ms?: number | null;
}

export type ChatChange =
  | { kind: "switch"; profile_id: string }
  | { kind: "new" }
  | { kind: "restore"; keep_current: boolean }
  | { kind: "forget" };

export interface Session {
  sequence: number;
  profile_id: string | null;
  draft: string;
  attachments: Attachment[];
  turns: Turn[];
  active_id: string | null;
  context_trimmed: boolean;
  previous_chat: { profile_id: string | null; turn_count: number } | null;
}

export interface Bootstrap {
  session: Session;
  settings: Settings;
  skills: Skill[];
  commands: PromptCommand[];
  shortcut: Shortcut;
  initial_call: boolean;
  update: UpdateSnapshot;
  voice: VoiceSnapshot;
}

export type Event =
  | { kind: "snapshot"; snapshot: Session }
  | { kind: "delta"; sequence: number; id: string; text: string };
