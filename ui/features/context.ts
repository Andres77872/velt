import type { Message } from "../lib/i18n";
import type { SettingsTab } from "../settings/panel";
import type { AppShellDom } from "../shell/template";
import type {
  DictationMode, PromptCommand, Session, Settings, Skill, UpdateSnapshot, VoiceEvent, VoiceInputMode,
} from "../types";
import type { PopupKind } from "../state/store";

export interface AppContext {
  dom: AppShellDom;

  // Settings panel coordination
  showSettings(tab?: SettingsTab, profileId?: string, target?: "search" | "key" | "model"): void;
  showUpdates(): void;
  showUpdateGuide(): Promise<void>;
  isRecordingShortcut(): boolean;
  requestCloseSettings(): Promise<void>;
  syncSettingsShortcut(): void;
  syncSettingsReleaseState(): void;
  onMicTestEnded(error: Message | null): void;

  // State setters & shell updates
  setSession(next: Session, restoreDraft?: boolean): void;
  setSettings(value: Settings): void;
  setSkills(values: Skill[]): void;
  setCommands(values: PromptCommand[]): void;
  applyUpdateState(snapshot: UpdateSnapshot): void;
  confirmRestartForUpdate(version: string): Promise<void>;

  // Composer & feed
  renderComposer(): void;
  updateSend(): void;
  updateNewChatButton(): void;
  renderShortcut(): void;
  updateDynamicHints(): void;
  sizeQuestion(): void;
  saveDraftSoon(): void;
  clearDraftTimer(): void;
  submit(): Promise<void>;
  enableVision(): Promise<void>;
  newChat(): Promise<void>;
  restoreChat(): Promise<void>;
  switchProfile(id: string): Promise<void>;
  renderFeed(follow?: boolean, relabel?: boolean): void;
  isFollowing(): boolean;
  toggleFollow(): void;
  reflowQuestions(): void;
  toggleReading(): void;
  leaveReading(): boolean;
  syncReadAloudButtons(): void;

  // Popovers
  showPopup(which: PopupKind): void;
  positionPopup(): void;
  renderSkillOptions(): void;
  renderDictationModeOptions(): void;
  selectDictationModeQuick(mode: DictationMode): Promise<void>;
  useSkill(skill: Skill): void;
  useCommand(command: PromptCommand): void;
  clearActiveCommand(): void;
  handlePopupKeydown(event: KeyboardEvent): void;
  handleCommandKeydown(event: KeyboardEvent): boolean;
  attachFrom(action: "attach-file" | "paste-image" | "paste-text"): Promise<void>;
  probeClipboardSoon(used?: boolean): void;

  // Window: launcher and panel
  exitLauncher(): Promise<void>;
  hidePanel(): Promise<void>;
  toggleSearch(): Promise<void>;
  toggleAlwaysOnTop(): Promise<void>;

  // Attachments
  openAttachmentPreview(id: string): Promise<void>;
  importPastedImage(file?: File, quietIfEmpty?: boolean): Promise<void>;
  setDropActive(active: boolean): void;
  isOtherEditable(target: EventTarget | null): boolean;

  // Voice chrome, dictation, call, read-aloud
  renderVoiceChrome(): void;
  applyVoiceEvent(ev: VoiceEvent): void;
  mountDictationVisualizer(canvasId: "#dictation-canvas" | "#ptt-canvas"): void;
  pushDictationFrame(frame: ArrayBuffer): void;
  stopDictationVisualizer(): void;
  startDictationClock(): void;
  stopDictationClock(): void;
  mountCallVisualizer(): { pushFrame(frame: ArrayBuffer): void; start(): void; stop(): void };
  stopCallVisualizer(): void;

  clearDictationSession(): void;
  lockHybridToToggle(): void;
  beginDictationSession(
    trigger: "pointer" | "keyboard" | "click",
    configuredMode: DictationMode,
    pointer: { pointerId: number; x: number; y: number } | null,
  ): Promise<void>;
  releaseDictationSession(kind: "finish" | "cancel" | "short_tap_cancel" | "silent_cancel"): Promise<void>;
  insertDictationText(text: string, autoSend: boolean): void;
  handleDictationPointerUp(pointerId: number): void;
  handleDictationPointerCancel(pointerId: number): void;
  handleDictationBlur(): void;

  startVoiceCallFlow(): Promise<void>;
  stopVoiceCallFlow(): Promise<void>;
  toggleVoiceMute(): Promise<void>;
  setCallInputMode(mode: VoiceInputMode): Promise<void>;
  interruptVoiceCall(): Promise<void>;
  isCallSpacePttTarget(target: EventTarget | null): boolean;
  handleSpacePttDown(event: KeyboardEvent): void;
  handleSpacePttUp(event: KeyboardEvent): void;
  handleCallPointerEnd(pointerId: number): void;
  handleCallBlur(): void;

  toggleReadAloud(turnId: string): Promise<void>;
  toggleReadAloudPause(): Promise<void>;
  stopReadAloud(): Promise<void>;
}
