import { Channel, invoke } from "@tauri-apps/api/core";
import type { Language } from "../lib/i18n";
import type {
  Appearance, AudioDevices, AudioSettings, Bootstrap, CatalogModel, ChatChange, ClipboardProbe, DictationMode, DictationResult,
  FishTtsModel, ImportCommandsResult, Profile, PromptCommand, SaveCommandInput, SearchProvider, Session, Settings,
  Skill, SkillFile, TextSize, UpdateSnapshot, VoiceCatalogPage, VoiceInputMode, VoiceSnapshot,
} from "../types";

export interface ProfileDraftInput {
  profile: Profile;
  key: string | null;
  sessionOnly: boolean;
  clearKey: boolean;
  sessionKeySource?: string;
}

export interface AskInput {
  profile_id: string;
  question: string;
  skill: string | null;
  references: string[];
}

export const ipc = {
  // Lifecycle
  bootstrap: () => invoke<Bootstrap>("bootstrap"),
  announceAnswerReady: () => invoke<boolean>("announce_answer_ready"),
  hidePanel: () => invoke<void>("hide_panel"),
  quit: () => invoke<void>("quit"),

  // Chat & Session
  draft: (text: string) => invoke<void>("draft", { text }),
  getSession: () => invoke<Session>("get_session"),
  ask: (input: AskInput) => invoke<Session>("ask", { input }),
  retry: (withoutSearch: boolean) => invoke<Session>("retry", { withoutSearch }),
  regenerate: (id: string) => invoke<Session>("regenerate", { id }),
  previewExchange: (id: string) => invoke<string>("preview_exchange", { id }),
  exportExchange: (id: string) => invoke<boolean>("export_exchange", { id }),
  stop: () => invoke<Session>("stop"),
  newChat: () => invoke<Session>("new_chat"),
  previousChatMismatch: () => invoke<string | null>("previous_chat_mismatch"),
  changeChat: (change: ChatChange, draft: string) => invoke<Session>("change_chat", { change, draft }),
  copyText: (value: string) => invoke<void>("copy_text", { value }),
  openCitation: (turnId: string | undefined, id: string | undefined) =>
    invoke<void>("open_citation", { turnId, id }),

  // Attachments
  attachFile: () => invoke<Session>("attach_file"),
  attachImage: (bytes: Uint8Array) => invoke<Session>("attach_image", bytes),
  attachPaths: (paths: string[]) => invoke<Session>("attach_paths", { paths }),
  attachText: (text: string) => invoke<Session>("attach_text", { text }),
  getAttachmentImage: (id: string) => invoke<ArrayBuffer>("get_attachment_image", { id }),
  clipboardImage: () => invoke<Session>("clipboard_image"),
  clipboardText: () => invoke<Session>("clipboard_text"),
  clipboardProbe: () => invoke<ClipboardProbe>("clipboard_probe"),
  removeAttachment: (id: string | undefined) => invoke<Session>("remove_attachment", { id }),

  // Settings & Profiles
  saveProfile: (input: ProfileDraftInput) => invoke<Settings>("save_profile", { ...input }),
  removeProfile: (id: string) => invoke<Settings>("remove_profile", { id }),
  saveSearchKey: (provider: SearchProvider, key: string | null, sessionOnly: boolean) =>
    invoke<Settings>("save_search_key", { provider, key, sessionOnly }),
  testConnectionDraft: (profile: Profile, key: string | null, clearKey: boolean) =>
    invoke<void>("test_connection_draft", { profile, key, clearKey }),
  listModels: (profile: Profile, key: string | null, clearKey: boolean) =>
    invoke<CatalogModel[]>("list_models", { profile, key, clearKey }),
  setShortcut: (shortcut: string, callShortcut: string) => invoke<void>("set_shortcut", { shortcut, callShortcut }),
  setLanguage: (language: Language) => invoke<Settings>("set_language", { language }),
  setFollowUps: (enabled: boolean) => invoke<Settings>("set_follow_ups", { enabled }),
  setNotifyWhenHidden: (enabled: boolean) => invoke<Settings>("set_notify_when_hidden", { enabled }),
  setHoldAnswerStart: (enabled: boolean) => invoke<Settings>("set_hold_answer_start", { enabled }),
  setAlwaysOnTop: (enabled: boolean) => invoke<Settings>("set_always_on_top", { enabled }),
  setHideOnBlur: (enabled: boolean) => invoke<Settings>("set_hide_on_blur", { enabled }),
  setAppearance: (appearance: Appearance) => invoke<Settings>("set_appearance", { appearance }),
  setTextSize: (size: TextSize) => invoke<Settings>("set_text_size", { size }),

  // Updates
  checkForUpdates: () => invoke<UpdateSnapshot>("check_for_updates"),
  setAutoUpdateCheck: (enabled: boolean) => invoke<Settings>("set_auto_update_check", { enabled }),
  skipUpdateVersion: (version: string) => invoke<Settings>("skip_update_version", { version }),
  installUpdate: () => invoke<UpdateSnapshot>("install_update"),
  cancelUpdateDownload: () => invoke<UpdateSnapshot>("cancel_update_download"),
  restartForUpdate: () => invoke<void>("restart_for_update"),
  openReleasePage: () => invoke<void>("open_release_page"),

  // Audio & Voice
  saveAudioSettings: (settings: AudioSettings) => invoke<Settings>("save_audio_settings", { settings }),
  saveFishAudioKey: (key: string | null, sessionOnly: boolean) =>
    invoke<Settings>("save_fish_audio_key", { key, sessionOnly }),
  testFishAudioKey: (key: string | null, clearKey: boolean) =>
    invoke<void>("test_fish_audio_key", { key, clearKey }),
  listAudioDevices: () => invoke<AudioDevices>("list_audio_devices"),
  listFishVoices: (args: {
    query: string;
    language: string | null;
    selfOnly: boolean;
    licensedOnly: boolean;
    page: number;
  }) => invoke<VoiceCatalogPage>("list_fish_voices", args),
  previewVoice: (model: FishTtsModel, voiceId: string, speed: number) =>
    invoke<void>("preview_voice", { model, voiceId, speed }),
  startMicTest: (device: string | null, onLevel: Channel<ArrayBuffer>) =>
    invoke<boolean>("start_mic_test", { device, onLevel }),
  stopMicTest: () => invoke<void>("stop_mic_test"),
  startDictation: (onLevel: Channel<ArrayBuffer>, mode: DictationMode) =>
    invoke<VoiceSnapshot>("start_dictation", { onLevel, mode }),
  stopDictation: (cancel: boolean, postRollMs: number, silent: boolean) =>
    invoke<DictationResult>("stop_dictation", { cancel, postRollMs, silent }),
  speakTurn: (turnId: string, onLevel: Channel<ArrayBuffer>) =>
    invoke<VoiceSnapshot>("speak_turn", { turnId, onLevel }),
  toggleSpeechPause: () => invoke<VoiceSnapshot>("toggle_speech_pause"),
  stopSpeech: () => invoke<VoiceSnapshot>("stop_speech"),
  startVoiceCall: (profileId: string, onLevel: Channel<ArrayBuffer>) =>
    invoke<VoiceSnapshot>("start_voice_call", { profileId, onLevel }),
  stopVoiceCall: () => invoke<VoiceSnapshot>("stop_voice_call"),
  setVoiceMute: (muted: boolean) => invoke<VoiceSnapshot>("set_voice_mute", { muted }),
  setCallInputMode: (mode: VoiceInputMode) => invoke<VoiceSnapshot>("set_call_input_mode", { mode }),
  voicePttPress: () => invoke<VoiceSnapshot>("voice_ptt_press"),
  voicePttRelease: () => invoke<VoiceSnapshot>("voice_ptt_release"),
  interruptVoice: () => invoke<VoiceSnapshot>("interrupt_voice"),

  // Skills
  readSkill: (name: string) => invoke<SkillFile>("read_skill", { name }),
  saveSkill: (markdown: string, revision: string | null) =>
    invoke<Skill[]>("save_skill", { markdown, revision }),
  toggleSkill: (name: string, enabled: boolean) =>
    invoke<Skill[]>("toggle_skill", { name, enabled }),
  importSkill: () => invoke<string | null>("import_skill"),
  skillReference: (name: string) => invoke<Skill[]>("skill_reference", { name }),
  removeSkillReference: (name: string, filename: string) =>
    invoke<Skill[]>("remove_skill_reference", { name, filename }),
  deleteSkill: (name: string) => invoke<Skill[]>("delete_skill", { name }),
  exportSkill: (name: string) => invoke<void>("export_skill", { name }),

  // Prompt Commands (#)
  listCommands: () => invoke<PromptCommand[]>("list_commands"),
  saveCommand: (input: SaveCommandInput) => invoke<PromptCommand[]>("save_command", { input }),
  toggleCommand: (id: string, enabled: boolean) => invoke<PromptCommand[]>("toggle_command", { id, enabled }),
  resetCommand: (id: string) => invoke<PromptCommand[]>("reset_command", { id }),
  deleteCommand: (id: string) => invoke<PromptCommand[]>("delete_command", { id }),
  exportCommands: () => invoke<boolean>("export_commands"),
  importCommands: () => invoke<ImportCommandsResult | null>("import_commands"),
};
