import { isTauri } from "@tauri-apps/api/core";
import { createAttachments } from "./features/attachments";
import { createComposer } from "./features/composer";
import type { AppContext } from "./features/context";
import { createFeed } from "./features/feed";
import { createNavigation } from "./features/navigation";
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
import { createBlurGuard, hasWorkInView } from "./shell/blur_guard";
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

  showSettings(tab, profileId, target) {
    popovers.showPopup(null);
    void launcher.exit().then(() => panel?.show(tab, profileId, target));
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
  enableVision: () => composer.enableVision(),
  newChat: () => navigation.newChat(),
  restoreChat: () => navigation.restoreChat(),
  switchProfile: (id) => navigation.switchProfile(id),

  renderFeed: (follow, relabel) => feed.renderFeed(follow, relabel),
  isFollowing: () => feed.isFollowing(),
  toggleFollow: () => feed.toggleFollow(),
  reflowQuestions: () => feed.reflowQuestions(),
  toggleReading: () => feed.toggleReading(),
  leaveReading: () => feed.leaveReading(),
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
  probeClipboardSoon,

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

  renderVoiceChrome() {
    voiceChrome.renderVoiceChrome();
    launcher.syncCall();
  },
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

  startVoiceCallFlow: () => voiceCall.startVoiceCallFlow(),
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
const navigation = createNavigation(ctx);
const shortcuts = createShortcuts(ctx, () => popovers.closeWithFocus());
const launcher = createLauncher(ctx);

setBeforeModal(() => launcher.exit());
observeDock(dom.panelRoot, required(".composer-wrap"), (height) => {
  launcher.onDockHeight(height);
  feed.onDockResize();
});
window.addEventListener("resize", () => launcher.onViewportResize());

let probeTimer = 0;
let probeSequence = 0;
/** Refresh offered types only. Copy and paste can change them without a focus event. */
function probeClipboardSoon(used = false) {
  if (!isTauri()) return;
  const sequence = ++probeSequence;
  window.clearTimeout(probeTimer);
  probeTimer = window.setTimeout(() => {
    void ipc.clipboardProbe().then((probe) => {
      if (sequence !== probeSequence) return;
      const before = appState.clipboard;
      const usedChange = used ? probe.change : before.usedChange;
      if (before.image === probe.image && before.text === probe.text && before.change === probe.change
          && before.usedChange === usedChange) return;
      appState.clipboard = { ...probe, usedChange };
      composer.renderComposer();
    }).catch(() => {});
  }, 150);
}
window.addEventListener("focus", () => probeClipboardSoon());
for (const name of ["copy", "cut"]) {
  document.addEventListener(name, (event) => {
    if (event.isTrusted && !document.querySelector("dialog[open]")) probeClipboardSoon();
  });
}

const blurGuard = createBlurGuard();
blurGuard.bind();

feed.bind();
popovers.bind();
attachments.bind();
dictation.bind();
voiceCall.bind();
composer.bind();
shortcuts.bind();

let callOnStartup = false;

function revealCall() {
  if (!appState.bootstrapped) {
    callOnStartup = true;
    return;
  }
  if (!document.querySelector("dialog[open]")) void task(() => ctx.startVoiceCallFlow());
}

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
      blurGuard.reset(false);
      if (opening === "call") {
        revealCall();
        return;
      }
      if (!document.querySelector("dialog[open]") && !dom.panelRoot.classList.contains("reading")) dom.question.focus();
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
      callOnStartup = false;
      blurGuard.reset(true);
      attachments.setDropActive(false);
      popovers.showPopup(null);
      if (launcher.eligible()) void launcher.enter();
    },
    onWindowFocused: () => blurGuard.onWindowFocused(),
    onBlurHide: () => {
      const { hide_on_blur: hideOnBlur, always_on_top: pinned } = appState.settings;
      if (!hideOnBlur || pinned || blurGuard.isInteractionActive() || hasWorkInView(dom.question.value)) return;
      void ctx.hidePanel();
    },
    onDragHover: (active) => {
      blurGuard.setFileDropHover(active);
      attachments.setDropActive(active);
    },
    onDragDrop: (paths) => {
      blurGuard.beginDropAttach();
      void task(async () => {
        try {
          composer.setSession(await ipc.attachPaths(paths));
          dom.question.focus();
        } finally {
          blurGuard.endDropAttach();
        }
      });
    },
  });

  const data = await ipc.bootstrap();
  appState.session = data.session.sequence >= appState.session.sequence ? data.session : appState.session;
  appState.settings = data.settings;
  document.documentElement.dataset.textSize = data.settings.text_size;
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
  if (data.initial_call || callOnStartup) revealCall();
}

void initialize().catch((error) => {
  appState.bootstrapped = true;
  dom.panelRoot.classList.remove("initializing");
  feed.renderFeed();
  composer.renderComposer();
  setStatus(errorText(error), true);
});
