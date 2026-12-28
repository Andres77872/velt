import { Channel } from "@tauri-apps/api/core";
import { ipc } from "../../ipc/commands";
import { displayDictationShortcut, required } from "../../lib/dom";
import { t } from "../../lib/i18n";
import { announce, setStatus, task } from "../../shell/status";
import { appState, currentProfile } from "../../state/store";
import type { DictationSession, PendingDictationRelease } from "../../state/store";
import type { DictationMode, DictationShortcut } from "../../types";
import type { AppContext } from "../context";

export const PTT_MIN_HOLD_MS = 220;
const HYBRID_HOLD_THRESHOLD_MS = 300;
const PTT_POST_ROLL_MS = 280;
const PTT_CANCEL_DISTANCE_PX = 72;
const PTT_CANCEL_HYSTERESIS_PX = 56;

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

export function matchesDictationKeyDown(event: KeyboardEvent, activeShortcut: DictationShortcut): boolean {
  switch (activeShortcut) {
    case "disabled":
      return false;
    case "primary_shift_space":
      return (event.metaKey || event.ctrlKey) && event.shiftKey && !event.altKey && event.code === "Space";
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

export function matchesDictationKeyUp(event: KeyboardEvent, activeShortcut: DictationShortcut): boolean {
  switch (activeShortcut) {
    case "disabled":
      return false;
    case "primary_shift_space":
      return event.code === "Space"
        || event.code === "ControlLeft" || event.code === "ControlRight"
        || event.code === "MetaLeft" || event.code === "MetaRight"
        || event.code === "ShiftLeft" || event.code === "ShiftRight";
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

export function createDictation(ctx: AppContext) {
  function clearDictationSession() {
    const cur = appState.dictationSession;
    if (!cur) return;
    window.clearTimeout(cur.hybridTimer);
    if (cur.pointerId !== null) {
      try {
        const btn = required("#dictate-button");
        if (btn.hasPointerCapture(cur.pointerId)) {
          btn.releasePointerCapture(cur.pointerId);
        }
      } catch {
        // Ignore synthetic or already-released captures
      }
    }
    appState.dictationSession = null;
  }

  function insertDictationText(text: string, autoSend: boolean) {
    const clean = text.trim();
    if (!clean) return;
    const question = ctx.dom.question;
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
    ctx.sizeQuestion();
    ctx.updateSend();
    ctx.updateNewChatButton();
    ctx.saveDraftSoon();
    announce(t("voice.dictate_done"));
    if (autoSend && currentProfile() && !appState.session.active_id) {
      void ctx.submit();
    } else {
      setStatus(t("voice.dictate_done"));
      question.focus();
    }
  }

  function lockHybridToToggle() {
    const cur = appState.dictationSession;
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
    ctx.renderComposer();
    ctx.mountDictationVisualizer("#dictation-canvas");
    if (cur.phase === "recording") required("#dictation-done").focus();
  }

  async function finishDictationFlow(cancel: boolean, postRollMs = 0, silent = false) {
    clearDictationSession();
    ctx.stopDictationClock();
    ctx.stopDictationVisualizer();
    const result = await ipc.stopDictation(cancel, postRollMs, silent);
    if (!result.cancelled && result.text) {
      insertDictationText(result.text, result.auto_send);
    } else {
      ctx.renderComposer();
      ctx.dom.question.focus();
    }
  }

  async function releaseDictationSession(
    kind: "finish" | "cancel" | "short_tap_cancel" | "silent_cancel",
  ) {
    const cur = appState.dictationSession;
    if (!cur) {
      if (appState.voice.mode === "dictation") {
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
      const tip = appState.settings.audio.dictation_shortcut === "disabled" ? t("voice.ptt_button_tip") : t("voice.ptt_hold_tip", {
        shortcut: displayDictationShortcut(appState.settings.audio.dictation_shortcut),
      });
      setStatus(tip);
      announce(tip);
    } else if (kind === "cancel") {
      setStatus(t("voice.dictate_cancelled"));
      announce(t("voice.dictate_cancelled"));
    }
  }

  async function beginDictationSession(
    trigger: "pointer" | "keyboard" | "click",
    configuredMode: DictationMode,
    pointer: { pointerId: number; x: number; y: number } | null,
  ) {
    if (appState.settings.fish_audio_key_state === "missing") {
      ctx.showSettings("voice");
      return;
    }
    if (
      appState.dictationSession
      || appState.voice.mode !== "idle"
      || appState.session.active_id
      || appState.pending
      || appState.importingPaste
    ) {
      return;
    }
    ctx.showPopup(null);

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
      id: ++appState.dictationSeq,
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
    appState.dictationSession = cur;

    if (interaction === "pending") {
      cur.hybridTimer = window.setTimeout(() => {
        if (appState.dictationSession?.id !== cur.id || cur.interaction !== "pending") return;
        cur.interaction = "ptt";
        ctx.renderComposer();
      }, HYBRID_HOLD_THRESHOLD_MS);
    }

    ctx.startDictationClock();
    ctx.renderComposer();
    ctx.mountDictationVisualizer(interaction === "ptt" || interaction === "pending" ? "#ptt-canvas" : "#dictation-canvas");

    const channel = new Channel<ArrayBuffer>();
    channel.onmessage = (frame) => ctx.pushDictationFrame(frame);

    try {
      appState.voice = await ipc.startDictation(channel, backendMode);
    } catch (error) {
      if (appState.dictationSession?.id === cur.id) clearDictationSession();
      ctx.stopDictationClock();
      ctx.stopDictationVisualizer();
      ctx.renderComposer();
      throw error;
    }

    if (appState.dictationSession?.id !== cur.id) {
      // Session was invalidated externally while starting — make sure mic never stays hot
      if (appState.voice.mode === "dictation") {
        void ipc.stopDictation(true, 0, true).catch(() => {});
      }
      return;
    }

    if (appState.voice.mode !== "dictation" || appState.voice.phase !== "recording") {
      // Backend cancelled or ended dictation before recording began (e.g. on_panel_hidden / immediate failure)
      clearDictationSession();
      ctx.stopDictationClock();
      ctx.stopDictationVisualizer();
      ctx.renderComposer();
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
      ctx.renderComposer();
      required("#dictation-done").focus();
      return;
    }

    ctx.renderComposer();
    if (cur.interaction === "toggle" || cur.interaction === "auto_stop") {
      required("#dictation-done").focus();
    }
  }

  function handlePointerUp(pointerId: number) {
    const cur = appState.dictationSession;
    if (!cur || cur.trigger !== "pointer" || cur.pointerId !== pointerId) return;
    const heldMs = performance.now() - cur.startedAt;
    if (cur.interaction === "pending") {
      lockHybridToToggle();
    } else if (cur.interaction === "ptt") {
      if (cur.cancelZone) void task(() => releaseDictationSession("cancel"));
      else if (heldMs < PTT_MIN_HOLD_MS) void task(() => releaseDictationSession("short_tap_cancel"));
      else void task(() => releaseDictationSession("finish"));
    }
    window.setTimeout(() => { appState.suppressNextDictateClick = false; }, 0);
  }

  function handlePointerCancel(pointerId: number) {
    const cur = appState.dictationSession;
    if (!cur || cur.trigger !== "pointer" || cur.pointerId !== pointerId) return;
    void task(() => releaseDictationSession("cancel"));
    window.setTimeout(() => { appState.suppressNextDictateClick = false; }, 0);
  }

  function handleBlur() {
    const cur = appState.dictationSession;
    if (cur && (cur.interaction === "ptt" || cur.interaction === "pending")) {
      const heldMs = performance.now() - cur.startedAt;
      if (cur.cancelZone || heldMs < 450) {
        void task(() => releaseDictationSession("cancel"));
      } else {
        void task(() => releaseDictationSession("finish"));
      }
    }
  }

  function bind() {
    const dictateBtnEl = required<HTMLButtonElement>("#dictate-button");
    dictateBtnEl.addEventListener("pointerdown", (event) => {
      if (event.button !== 0 || dictateBtnEl.disabled) return;
      const mode = appState.settings.audio.dictation_mode;
      if (mode !== "push_to_talk" && mode !== "hybrid") return;
      event.preventDefault();
      appState.suppressNextDictateClick = true;
      if (appState.settings.fish_audio_key_state === "missing") {
        window.setTimeout(() => { appState.suppressNextDictateClick = false; }, 0);
        ctx.showSettings("voice");
        return;
      }
      if (appState.dictationSession?.interaction === "toggle" || appState.dictationSession?.interaction === "auto_stop") {
        window.setTimeout(() => { appState.suppressNextDictateClick = false; }, 0);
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
      const cur = appState.dictationSession;
      if (!cur || cur.trigger !== "pointer" || cur.pointerId !== event.pointerId) return;
      if (cur.phase === "starting" && cur.pendingRelease !== null && cur.pendingRelease !== "lock_toggle") return;
      const dist = Math.hypot(event.clientX - cur.startX, event.clientY - cur.startY);
      if (cur.interaction === "pending" && dist >= PTT_CANCEL_DISTANCE_PX) {
        window.clearTimeout(cur.hybridTimer);
        cur.hybridTimer = 0;
        cur.interaction = "ptt";
        cur.cancelZone = true;
        ctx.renderVoiceChrome();
        return;
      }
      if (cur.interaction !== "ptt") return;
      if (!cur.cancelZone && dist >= PTT_CANCEL_DISTANCE_PX) {
        cur.cancelZone = true;
        ctx.renderVoiceChrome();
      } else if (cur.cancelZone && dist <= PTT_CANCEL_HYSTERESIS_PX) {
        cur.cancelZone = false;
        ctx.renderVoiceChrome();
      }
    });
  }

  return {
    clearDictationSession,
    lockHybridToToggle,
    beginDictationSession,
    releaseDictationSession,
    insertDictationText,
    handlePointerUp,
    handlePointerCancel,
    handleBlur,
    bind,
  };
}
