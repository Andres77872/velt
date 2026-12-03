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

export interface CatalogModel {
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
  tools: { web_search: boolean; read_attachment: boolean; search_provider?: SearchProvider | null };
  key_state: KeyState;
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

export interface Settings {
  language: Language;
  profiles: Profile[];
  selected_profile: string;
  search_key_states: Record<SearchProvider, KeyState>;
  shortcut: string;
  disabled_skills: string[];
  updates: UpdateSettings;
}

export interface Skill {
  name: string;
  description: string;
  revision: string;
  references: string[];
  enabled: boolean;
}

export interface Shortcut {
  requested: string;
  effective: string | null;
  detail: Message;
}

export interface Citation {
  id: string;
  title: string;
  url: string;
  end: number | null;
}

export interface Attachment {
  id: string;
  name: string;
  kind: "image" | "text";
  bytes: number;
  preview: string | null;
}

export interface Turn {
  id: string;
  question: string;
  answer: string;
  citations: Citation[];
  attachments: string[];
  skill: string | null;
  skill_revision: string | null;
  state: "running" | "complete" | "failed" | "stopped";
  status: Message | null;
  search_service?: string | null;
}

export interface Session {
  sequence: number;
  profile_id: string | null;
  draft: string;
  attachments: Attachment[];
  turns: Turn[];
  active_id: string | null;
  context_trimmed: boolean;
}

export interface Bootstrap {
  session: Session;
  settings: Settings;
  skills: Skill[];
  shortcut: Shortcut;
  update: UpdateSnapshot;
}

export type Event =
  | { kind: "snapshot"; snapshot: Session }
  | { kind: "delta"; sequence: number; id: string; text: string };
import type { Language, Message } from "./i18n";

