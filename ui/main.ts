import { isTauri } from "@tauri-apps/api/core";
import { createAttachments } from "./features/attachments";
import { createComposer } from "./features/composer";
import type { AppContext } from "./features/context";
import { createFeed } from "./features/feed";
import { createPopovers } from "./features/popovers";
import { createShortcuts } from "./features/shortcuts";
import { createVoiceCall } from "./features/voice/call";
import { createVoiceChrome } from "./features/voice/chrome";
import { createDictation } from "./features/voice/dictation";
import { createReadAloud } from "./features/voice/read_aloud";
import { ipc } from "./ipc/commands";
import { announcePanelReady, subscribeDesktopEvents } from "./ipc/events";
import { errorText, required, setBeforeModal } from "./lib/dom";
import { localizeMarkup, setLanguage, t } from "./lib/i18n";
import { SettingsPanel } from "./settings/panel";
import type { SettingsTab } from "./settings/panel";
import { observeDock } from "./shell/dock";
import { createLauncher } from "./shell/launcher";
import { setStatus, task } from "./shell/status";
import { mountAppShell } from "./shell/template";
import { applyAppearance } from "./shell/theme";
import {
  confirmRestartForUpdate, isManualUpgradeWarning, renderUpdateChrome, showManualUpgradeMessage,
} from "./shell/updates";
import { appState, currentProfile } from "./state/store";
import type { UpdateSnapshot } from "./types";
import "./style.css";

const dom = mountAppShell();
let panel: SettingsPanel | undefined;

const ctx: AppContext = {
  dom,

  showSettings(tab?: SettingsTab, profileId?: string) {
    popovers.showPopup(null);
    void launcher.exit().then(() => panel?.show(tab, profileId));
  },
  showUpdates() {
    popovers.showPopup(null);
    if (isManualUpgradeWarning()) {
      void ctx.showUpdateGuide();
      return;
    }
    void launcher.exit().then(() => panel?.showUpdates());
  },
  async showUpdateGuide() {
    popovers.showPopup(null);
    const shown = await showManualUpgradeMessage(
      (value) => composer.setSettings(value),
      (msg) => setStatus(msg),
    );
    if (!shown) {
      await launcher.exit();
      panel?.showUpdates();
    }
  },
  isRecordingShortcut: () => panel?.isRecordingShortcut() ?? false,
  requestCloseSettings: async () => { await panel?.requestClose(); },
  syncSettingsShortcut: () => panel?.syncShortcut(),
  syncSettingsReleaseState: () => panel?.syncReleaseState(),
  onMicTestEnded: (error) => panel?.onMicTestEnded(error),

  setSession: (next, restoreDraft) => composer.setSession(next, restoreDraft),
  setSettings: (value) => composer.setSettings(value),
  setSkills: (values) => composer.setSkills(values),
  setCommands: (values) => composer.setCommands(values),
  applyUpdateState(snapshot: UpdateSnapshot) {
    appState.updateSnapshot = snapshot;
    renderUpdateChrome();
    panel?.syncReleaseState();
  },
  confirmRestartForUpdate: (version) => confirmRestartForUpdate(version, dom.question),

  renderComposer: () => composer.renderComposer(),
  updateSend: () => composer.updateSend(),
  updateNewChatButton: () => composer.updateNewChatButton(),
  renderShortcut: () => composer.renderShortcut(),
  updateDynamicHints: () => composer.updateDynamicHints(),
  sizeQuestion: () => composer.sizeQuestion(),
  saveDraftSoon: () => composer.saveDraftSoon(),
  clearDraftTimer: () => composer.clearDraftTimer(),
  submit: () => composer.submit(),
  newChat: (confirmed) => composer.newChat(confirmed),

  renderFeed: (follow, relabel) => feed.renderFeed(follow, relabel),
  isFollowing: () => feed.isFollowing(),
  revealLatest: () => feed.revealLatest(),
  syncReadAloudButtons: () => feed.syncReadAloudButtons(),

  showPopup: (which) => popovers.showPopup(which),
  positionPopup: () => popovers.positionPopup(),
  renderSkillOptions: () => popovers.renderSkillOptions(),
  renderDictationModeOptions: () => popovers.renderDictationModeOptions(),
  selectDictationModeQuick: (mode) => popovers.selectDictationModeQuick(mode),
  useSkill: (skill) => popovers.useSkill(skill),
  useCommand: (command) => popovers.useCommand(command),
  clearActiveCommand: () => popovers.clearActiveCommand(),
  handlePopupKeydown: (event) => popovers.handlePopupKeydown(event),
  handleCommandKeydown: (event) => popovers.handleCommandKeydown(event),
  attachFrom: (action) => popovers.attachFrom(action),

  exitLauncher: () => launcher.exit(),
  async hidePanel() {
    popovers.showPopup(null);
    await ipc.hidePanel();
    // Hidden with an empty session: shrink to the launcher now so the next reveal shows it without a resize.
    if (launcher.eligible()) await launcher.enter();
  },
  toggleSearch: () => composer.toggleSearch(),
  toggleAlwaysOnTop: () => composer.toggleAlwaysOnTop(),

  openAttachmentPreview: (id) => attachments.openAttachmentPreview(id),
  importPastedImage: (file, quietIfEmpty) => attachments.importPastedImage(file, quietIfEmpty),
  setDropActive: (active) => attachments.setDropActive(active),
  isOtherEditable: (target) => attachments.isOtherEditable(target),

  renderVoiceChrome: () => voiceChrome.renderVoiceChrome(),
  applyVoiceEvent: (ev) => voiceChrome.applyVoiceEvent(ev),
  mountDictationVisualizer: (canvasId) => voiceChrome.mountDictationVisualizer(canvasId),
  pushDictationFrame: (frame) => voiceChrome.pushDictationFrame(frame),
  stopDictationVisualizer: () => voiceChrome.stopDictationVisualizer(),
  startDictationClock: () => voiceChrome.startDictationClock(),
  stopDictationClock: () => voiceChrome.stopDictationClock(),
  mountCallVisualizer: () => voiceChrome.mountCallVisualizer(),
  stopCallVisualizer: () => voiceChrome.stopCallVisualizer(),

  clearDictationSession: () => dictation.clearDictationSession(),
  lockHybridToToggle: () => dictation.lockHybridToToggle(),
  beginDictationSession: (trigger, mode, pointer) => dictation.beginDictationSession(trigger, mode, pointer),
  releaseDictationSession: (kind) => dictation.releaseDictationSession(kind),
  insertDictationText: (text, autoSend) => dictation.insertDictationText(text, autoSend),
  handleDictationPointerUp: (id) => dictation.handlePointerUp(id),
  handleDictationPointerCancel: (id) => dictation.handlePointerCancel(id),
  handleDictationBlur: () => dictation.handleBlur(),

  async startVoiceCallFlow() {
    await launcher.exit();
    await voiceCall.startVoiceCallFlow();
  },
  stopVoiceCallFlow: () => voiceCall.stopVoiceCallFlow(),
  toggleVoiceMute: () => voiceCall.toggleVoiceMute(),
  setCallInputMode: (mode) => voiceCall.setCallInputMode(mode),
  interruptVoiceCall: () => voiceCall.interruptVoiceCall(),
  isCallSpacePttTarget: (target) => voiceCall.isCallSpacePttTarget(target),
  handleSpacePttDown: (event) => voiceCall.handleSpacePttDown(event),
  handleSpacePttUp: (event) => voiceCall.handleSpacePttUp(event),
  handleCallPointerEnd: (id) => voiceCall.handlePointerEnd(id),
  handleCallBlur: () => voiceCall.handleBlur(),

  toggleReadAloud: (turnId) => readAloud.toggleReadAloud(turnId),
  toggleReadAloudPause: () => readAloud.toggleReadAloudPause(),
  stopReadAloud: () => readAloud.stopReadAloud(),
};

const feed = createFeed(ctx);
const popovers = createPopovers(ctx);
const attachments = createAttachments(ctx);
const voiceChrome = createVoiceChrome(ctx);
const dictation = createDictation(ctx);
const voiceCall = createVoiceCall(ctx);
const readAloud = createReadAloud(ctx);
const composer = createComposer(ctx);
const shortcuts = createShortcuts(ctx, () => popovers.closeWithFocus());
const launcher = createLauncher(ctx);

setBeforeModal(() => launcher.exit());
observeDock(dom.panelRoot, required(".composer-wrap"), (height) => {
  launcher.onDockHeight(height);
  feed.onDockResize();
});
window.addEventListener("resize", () => launcher.onViewportResize());

let probeTimer = 0;
/** Clipboard type check (never its contents) on reveal and focus, for the offer chip and the @ menu. */
function probeClipboardSoon() {
  if (!isTauri()) return;
  window.clearTimeout(probeTimer);
  probeTimer = window.setTimeout(() => {
    void ipc.clipboardProbe().then((probe) => {
      const before = appState.clipboard;
      if (before.image === probe.image && before.text === probe.text && before.change === probe.change) return;
      appState.clipboard = { ...before, ...probe };
      composer.renderComposer();
    }).catch(() => {});
  }, 150);
}
window.addEventListener("focus", probeClipboardSoon);

// Native <select> popups (especially on WebKitGTK) temporarily blur the window while open;
// track open select menus so auto-hide on focus loss does not dismiss Velt mid-selection.
let selectPopupOpen = false;
document.addEventListener("pointerdown", (event) => {
  selectPopupOpen = event.target instanceof HTMLSelectElement;
}, true);
document.addEventListener("keydown", (event) => {
  if (
    event.target instanceof HTMLSelectElement
    && (event.key === " " || event.key === "Enter" || event.key === "ArrowDown" || event.key === "ArrowUp")
  ) {
    selectPopupOpen = true;
  } else if (event.key === "Escape") {
    selectPopupOpen = false;
  }
}, true);
document.addEventListener("change", (event) => {
  if (event.target instanceof HTMLSelectElement) selectPopupOpen = false;
}, true);
document.addEventListener("focusout", (event) => {
  if (event.target instanceof HTMLSelectElement) selectPopupOpen = false;
}, true);
window.addEventListener("focus", () => {
  selectPopupOpen = false;
});

feed.bind();
popovers.bind();
attachments.bind();
dictation.bind();
voiceCall.bind();
composer.bind();
shortcuts.bind();

async function initialize() {
  composer.updateDynamicHints();
  if (!isTauri()) {
    appState.bootstrapped = true;
    dom.panelRoot.classList.remove("initializing");
    feed.renderFeed();
    composer.renderComposer();
    setStatus(t("app.resolve_in_desktop"));
    return;
  }

  await subscribeDesktopEvents({
    onAssistantEvent: (payload) => feed.onAssistantEvent(payload),
    onVoiceEvent: (payload) => voiceChrome.applyVoiceEvent(payload),
    onUpdateState: (payload) => ctx.applyUpdateState(payload),
    onOpenSettingsUpdates: () => {
      ctx.showUpdates();
    },
    onRequestUpdateRestart: () => {
      if (appState.updateSnapshot.state.status === "ready_to_restart") {
        const version = appState.updateSnapshot.state.update.version;
        void task(() => ctx.confirmRestartForUpdate(version));
      }
    },
    onShortcutStatus: (payload) => {
      appState.shortcut = payload;
      composer.renderShortcut();
      panel?.syncShortcut();
    },
    onPanelRevealed: (opening) => {
      appState.lastRevealedAt = performance.now();
      selectPopupOpen = false;
      if (!document.querySelector("dialog[open]")) dom.question.focus();
      probeClipboardSoon();
      // Only the global shortcut asks for the quick input; the tray and a launch ask for the panel.
      // `focus` brings an already-visible window forward without reshaping it.
      if (opening === "panel") void launcher.openPanel().finally(() => announcePanelReady().catch(() => {}));
      void ipc.getSession().then((value) => {
        composer.setSession(value);
        if (opening === "quick" && launcher.eligible()) void launcher.enter();
      }).catch(() => {});
    },
    onPanelHidden: () => {
      selectPopupOpen = false;
      popovers.showPopup(null);
      if (launcher.eligible()) void launcher.enter();
    },
    onBlurHide: () => {
      if (!appState.settings.always_on_top && !selectPopupOpen) {
        void ctx.hidePanel();
      }
    },
    onDragHover: (active) => attachments.setDropActive(active),
    onDragDrop: (paths) => {
      void task(async () => {
        composer.setSession(await ipc.attachPaths(paths));
        dom.question.focus();
      });
    },
  });

  const data = await ipc.bootstrap();
  appState.session = data.session.sequence >= appState.session.sequence ? data.session : appState.session;
  appState.settings = data.settings;
  applyAppearance(appState.settings.appearance);
  setLanguage(appState.settings.language);
  localizeMarkup(dom.root);
  composer.updateDynamicHints();
  appState.skills = data.skills;
  appState.commands = data.commands;
  appState.shortcut = data.shortcut;
  appState.updateSnapshot = data.update;
  appState.voice = data.voice;

  panel = new SettingsPanel(dom.settingsDialog, {
    onSettings: (value) => composer.setSettings(value),
    onSkills: (value) => composer.setSkills(value),
    onSkill: (skill) => popovers.useSkill(skill),
    onCommands: (value) => composer.setCommands(value),
    onCommand: (command) => popovers.useCommand(command),
    onUpdateState: (snapshot) => ctx.applyUpdateState(snapshot),
    onRequestRestart: (version) => ctx.confirmRestartForUpdate(version),
    onShowUpdateGuide: async (onStatus) => {
      await showManualUpgradeMessage((value) => composer.setSettings(value), onStatus);
    },
  });

  renderUpdateChrome();
  dom.question.value = appState.session.draft;
  appState.bootstrapped = true;
  dom.panelRoot.classList.remove("initializing");
  feed.renderFeed();
  composer.renderComposer();
  composer.sizeQuestion();
  probeClipboardSoon();
  if (!currentProfile() && !appState.session.turns.length && !appState.session.draft.trim() && !appState.session.attachments.length) {
    required("#setup button.primary").focus();
  } else {
    dom.question.focus();
  }
}

void initialize().catch((error) => {
  appState.bootstrapped = true;
  dom.panelRoot.classList.remove("initializing");
  feed.renderFeed();
  composer.renderComposer();
  setStatus(errorText(error), true);
});
