import { Channel } from "@tauri-apps/api/core";
import { ipc } from "../../ipc/commands";
import { required } from "../../lib/dom";
import { appState, currentProfile } from "../../state/store";
import type { VoiceInputMode } from "../../types";
import type { AppContext } from "../context";

export function isCallSpacePttTarget(target: EventTarget | null): boolean {
  return !(target instanceof HTMLElement
    && target.closest("input, textarea, select, [contenteditable]"));
}

export function createVoiceCall(ctx: AppContext) {
  async function startVoiceCallFlow() {
    if (appState.startingVoiceCall) return;
    const profile = currentProfile();
    if (!profile) {
      ctx.showSettings("connections");
      return;
    }
    if (appState.settings.fish_audio_key_state === "missing") {
      ctx.showSettings("voice");
      return;
    }
    appState.startingVoiceCall = true;
    ctx.showPopup(null);
    const viz = ctx.mountCallVisualizer();
    const channel = new Channel<ArrayBuffer>();
    channel.onmessage = (frame) => viz.pushFrame(frame);
    try {
      appState.voice = await ipc.startVoiceCall(profile.id, channel);
      if (appState.voice.mode === "call") {
        viz.start();
        ctx.renderComposer();
        const focusTarget = appState.voice.input_mode === "push_to_talk" && !appState.voice.muted
          ? "#voice-ptt-hold-btn"
          : "#voice-mute-btn";
        required(focusTarget).focus();
      } else {
        viz.stop();
        ctx.renderComposer();
      }
    } catch (error) {
      viz.stop();
      ctx.renderComposer();
      throw error;
    } finally {
      appState.startingVoiceCall = false;
    }
  }

  async function stopVoiceCallFlow() {
    appState.voice = await ipc.stopVoiceCall();
    ctx.renderComposer();
    ctx.dom.question.focus();
  }

  async function toggleVoiceMute() {
    appState.voice = await ipc.setVoiceMute(!appState.voice.muted);
    ctx.renderVoiceChrome();
  }

  async function setCallInputMode(nextMode: VoiceInputMode) {
    if (nextMode !== "push_to_talk") {
      appState.spacePttHeld = false;
      appState.callPointerPttId = null;
    }
    const caption = required("#voice-caption");
    caption.hidden = true;
    caption.textContent = "";
    appState.voice = await ipc.setCallInputMode(nextMode);
    ctx.renderVoiceChrome();
  }

  async function interruptVoiceCall() {
    appState.voice = await ipc.interruptVoice();
    ctx.renderVoiceChrome();
  }

  function handleSpacePttDown(event: KeyboardEvent) {
    event.preventDefault();
    appState.spacePttConsumed = true;
    if (event.repeat) return;
    if (!appState.spacePttHeld && !appState.voice.muted) {
      appState.spacePttHeld = true;
      if (appState.callPointerPttId === null) {
        void ipc.voicePttPress().then((snap) => {
          appState.voice = snap;
          ctx.renderVoiceChrome();
        }).catch(() => {});
      }
    }
  }

  function handleSpacePttUp(event: KeyboardEvent) {
    event.preventDefault();
    appState.spacePttConsumed = false;
    if (appState.spacePttHeld) {
      appState.spacePttHeld = false;
      if (appState.callPointerPttId === null) {
        void ipc.voicePttRelease().then((snap) => {
          appState.voice = snap;
          ctx.renderVoiceChrome();
        }).catch(() => {});
      }
    }
  }

  function handlePointerEnd(pointerId: number) {
    if (appState.callPointerPttId === pointerId) {
      appState.callPointerPttId = null;
      if (!appState.spacePttHeld) {
        void ipc.voicePttRelease().then((snap) => {
          appState.voice = snap;
          ctx.renderVoiceChrome();
        }).catch(() => {});
      }
    }
  }

  function handleBlur() {
    appState.spacePttConsumed = false;
    if (appState.spacePttHeld || appState.callPointerPttId !== null) {
      appState.spacePttHeld = false;
      appState.callPointerPttId = null;
      void ipc.voicePttRelease().then((snap) => {
        appState.voice = snap;
        ctx.renderVoiceChrome();
      }).catch(() => {});
    }
  }

  function bind() {
    const callPttHoldBtn = required<HTMLButtonElement>("#voice-ptt-hold-btn");
    callPttHoldBtn.addEventListener("pointerdown", (event) => {
      if (event.button !== 0 || appState.voice.mode !== "call" || appState.voice.input_mode !== "push_to_talk" || appState.voice.muted) {
        return;
      }
      event.preventDefault();
      appState.callPointerPttId = event.pointerId;
      try { callPttHoldBtn.setPointerCapture(event.pointerId); } catch { /* ignore */ }
      if (!appState.spacePttHeld) {
        void ipc.voicePttPress().then((snap) => {
          appState.voice = snap;
          ctx.renderVoiceChrome();
        }).catch(() => {});
      }
    });
  }

  return {
    startVoiceCallFlow,
    stopVoiceCallFlow,
    toggleVoiceMute,
    setCallInputMode,
    interruptVoiceCall,
    isCallSpacePttTarget,
    handleSpacePttDown,
    handleSpacePttUp,
    handlePointerEnd,
    handleBlur,
    bind,
  };
}
