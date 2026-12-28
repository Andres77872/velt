import { AudioVisualizer } from "../../lib/audio_viz";
import { displayDictationShortcut, escape, icon, primaryShortcut, required } from "../../lib/dom";
import { messageText, t } from "../../lib/i18n";
import { announce, setStatus } from "../../shell/status";
import { appState, VOICE_ERROR_KEYS } from "../../state/store";
import type { VoiceEvent } from "../../types";
import type { AppContext } from "../context";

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

export function createVoiceChrome(ctx: AppContext) {
  let dictationVisualizer: AudioVisualizer | null = null;
  let callVisualizer: AudioVisualizer | null = null;
  let dictationStartMs = 0;
  let dictationTimer = 0;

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

  function pushDictationFrame(frame: ArrayBuffer) {
    dictationVisualizer?.pushFrame(frame);
  }

  function stopDictationVisualizer() {
    dictationVisualizer?.stop();
  }

  function mountCallVisualizer() {
    const canvas = required<HTMLCanvasElement>("#voice-call-canvas");
    callVisualizer?.stop();
    const viz = new AudioVisualizer(canvas, "bars");
    callVisualizer = viz;
    return viz;
  }

  function stopCallVisualizer() {
    callVisualizer?.stop();
  }

  function renderVoiceChrome() {
    const { voice, dictationSession, settings } = appState;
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
    const keys = required("#mode-keys");
    const hint = inCall ? t("voice.footer_call", { shortcut: primaryShortcut(`${t("key.shift")}+L`) })
      : inAnyRecording || inTranscribing ? t("voice.footer_dictate")
      : voice.mode === "read_aloud" ? t("voice.footer_speech")
      : appState.session.active_id ? t("app.stop_or_hide", { shortcut: primaryShortcut(".") }) : "";
    if (keys.textContent !== hint) keys.textContent = hint;
    keys.hidden = !hint;

    ctx.dom.composer.hidden = inCall;
    ctx.dom.composer.classList.toggle("dictating", inAnyRecording && !inCancelZone);
    ctx.dom.composer.classList.toggle("ptt-cancel-zone", inCancelZone);
    ctx.dom.composer.classList.toggle("transcribing", inTranscribing);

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
      const muteLabel = t(voice.muted ? "voice.unmute" : "voice.mute");
      muteBtn.title = muteLabel;
      muteBtn.innerHTML = `${icon(voice.muted ? "mic-off" : "mic")}<span id="voice-mute-label">${escape(t("voice.mute"))}</span>`;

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

    ctx.syncReadAloudButtons();
  }

  function applyVoiceEvent(ev: VoiceEvent) {
    if (ev.kind === "mic_test_ended") {
      ctx.onMicTestEnded(ev.error);
      return;
    }
    if (ev.kind === "live_caption") {
      // Calls keep the transcript as real turns ("Spoken" question bubbles); the words still being
      // recognised show in the dock's hint line instead of a separate caption row.
      required("#voice-caption").hidden = true;
      if (appState.voice.mode !== "call") return;
      const hint = required("#voice-dock-hint");
      const text = ev.text.trim();
      if (text && !ev.is_final) hint.textContent = `“${text}”`;
      else renderVoiceChrome();
      return;
    }
    if (ev.kind === "dictation_complete") {
      ctx.clearDictationSession();
      ctx.insertDictationText(ev.text, ev.auto_send);
      return;
    }
    if (ev.kind === "dictation_cancelled") {
      ctx.clearDictationSession();
      const msg = ev.reason ? messageText(ev.reason) : t("voice.dictate_cancelled");
      setStatus(msg);
      announce(msg);
      ctx.renderComposer();
      ctx.dom.question.focus();
      return;
    }
    const prev = appState.voice;
    appState.voice = ev.snapshot;
    if (appState.voice.mode !== "call" || appState.voice.input_mode !== "push_to_talk") {
      appState.spacePttHeld = false;
      appState.callPointerPttId = null;
    }
    if (appState.voice.mode === "idle" && appState.dictationSession && appState.dictationSession.phase !== "starting") {
      ctx.clearDictationSession();
    }
    if (appState.voice.mode === "dictation" && appState.voice.phase === "transcribing" && appState.dictationSession) {
      ctx.clearDictationSession();
    }
    if (appState.voice.error) {
      const isVoiceConfig = VOICE_ERROR_KEYS.has(appState.voice.error.key);
      setStatus(messageText(appState.voice.error), true, isVoiceConfig ? "open-voice-settings" : undefined);
      announce(messageText(appState.voice.error));
    } else if (prev.mode !== appState.voice.mode || prev.phase !== appState.voice.phase) {
      if (appState.voice.mode === "idle" && prev.mode === "call") {
        announce(t("voice.call_ended"));
      } else if (appState.voice.status) {
        announce(messageText(appState.voice.status));
      }
    }
    ctx.renderComposer();
    if (
      prev.mode === "dictation"
      && appState.voice.mode === "idle"
      && !document.querySelector("dialog[open]")
      && (document.activeElement === document.body
        || required("#dictation-bar").contains(document.activeElement))
    ) {
      ctx.dom.question.focus();
    }
  }

  return {
    startDictationClock,
    stopDictationClock,
    mountDictationVisualizer,
    pushDictationFrame,
    stopDictationVisualizer,
    mountCallVisualizer,
    stopCallVisualizer,
    renderVoiceChrome,
    applyVoiceEvent,
  };
}
