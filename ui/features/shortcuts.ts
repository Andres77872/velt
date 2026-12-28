import { isTauri } from "@tauri-apps/api/core";
import { ipc } from "../ipc/commands";
import { matchesGlobalShortcut, MODIFIER_CODES, required } from "../lib/dom";
import { t } from "../lib/i18n";
import { flashCopied, setStatus, task } from "../shell/status";
import { dismissUpdateBanner } from "../shell/updates";
import { appState } from "../state/store";
import type { DictationMode, VoiceInputMode } from "../types";
import type { AppContext } from "./context";
import { showGuide } from "./guide";
import { editQuestion, exportExchange, regenerate } from "./answer_actions";
import { matchesDictationKeyDown, matchesDictationKeyUp, PTT_MIN_HOLD_MS } from "./voice/dictation";

export function createShortcuts(
  ctx: AppContext,
  closePopupWithFocus: () => boolean,
) {
  async function handleAction(action: string, element: HTMLElement) {
    const id = element.dataset.id;
    if (action === "shortcuts" || action === "more-actions") {
      ctx.showPopup(null);
      await showGuide(action === "shortcuts" ? "shortcuts" : "actions");
    }
    if (action === "settings") ctx.showSettings();
    if (action === "update-view") {
      ctx.showPopup(null);
      ctx.showUpdates();
    }
    if (action === "update-guide") {
      ctx.showPopup(null);
      await ctx.showUpdateGuide();
    }
    if (action === "update-restart" && id) {
      await ctx.confirmRestartForUpdate(id);
    }
    if (action === "dismiss-update") {
      dismissUpdateBanner();
    }
    if (action === "manage-skills" || action === "recover-skills") ctx.showSettings("skills");
    if (action === "recover-commands") ctx.showSettings("commands");
    if (action === "recover-connection") ctx.showSettings("connections", id);
    if (action === "add-key") ctx.showSettings("connections", id, "key");
    if (action === "recover-search") ctx.showSettings("tools", id, "search");
    if (action === "recover-tools") ctx.showSettings("tools");
    if (action === "open-voice-settings") { setStatus(); ctx.showSettings("voice"); }
    if (action === "enable-vision") await ctx.enableVision();
    if (action === "dictate-start") {
      if (appState.suppressNextDictateClick) {
        appState.suppressNextDictateClick = false;
        return;
      }
      if (appState.dictationSession?.interaction === "toggle" || appState.dictationSession?.interaction === "auto_stop"
        || (appState.voice.mode === "dictation" && appState.voice.phase === "recording")) {
        await ctx.releaseDictationSession("finish");
      } else {
        await ctx.beginDictationSession("click", appState.settings.audio.dictation_mode, null);
      }
    }
    if (action === "dictate-stop") await ctx.releaseDictationSession("finish");
    if (action === "dictate-cancel") await ctx.releaseDictationSession("cancel");
    if (action === "dictation-mode-menu") {
      ctx.showPopup(appState.popup === "dictation-mode" ? null : "dictation-mode");
      if (appState.popup === "dictation-mode") {
        const checked = document.querySelector<HTMLButtonElement>('#dictation-mode-menu [aria-checked="true"]')
          ?? document.querySelector<HTMLButtonElement>("#dictation-mode-menu button");
        checked?.focus();
      }
    }
    if (action === "choose-dictation-mode" && (id === "toggle" || id === "push_to_talk" || id === "hybrid" || id === "auto_stop")) {
      await ctx.selectDictationModeQuick(id as DictationMode);
    }
    if (action === "voice-start") await ctx.startVoiceCallFlow();
    if (action === "voice-end") await ctx.stopVoiceCallFlow();
    if (action === "voice-mute") await ctx.toggleVoiceMute();
    if (action === "voice-input-mode" && (id === "hands_free" || id === "push_to_talk")) {
      await ctx.setCallInputMode(id as VoiceInputMode);
    }
    if (action === "voice-interrupt") await ctx.interruptVoiceCall();
    if (action === "listen" && id) await ctx.toggleReadAloud(id);
    if (action === "listen-pause") await ctx.toggleReadAloudPause();
    if (action === "dismiss-alert") setStatus();
    if (action === "new") await ctx.newChat();
    if (action === "previous-chat") await ctx.restoreChat();
    if (action === "expand-panel") {
      ctx.showPopup(null);
      await ctx.exitLauncher();
      ctx.sizeQuestion();
      ctx.dom.question.focus();
    }
    if (action === "hide") await ctx.hidePanel();
    if (action === "toggle-pin") await ctx.toggleAlwaysOnTop();
    if (action === "toggle-search") await ctx.toggleSearch();
    if (action === "suggest-screenshot" || action === "suggest-clipboard") {
      // Attach from the clipboard and draft the request; the reader sends it with Enter.
      await ctx.attachFrom(action === "suggest-screenshot" ? "paste-image" : "paste-text");
      if (!ctx.dom.question.value.trim()) {
        ctx.dom.question.value = t(action === "suggest-screenshot" ? "app.suggest_screenshot" : "app.suggest_clipboard");
        ctx.sizeQuestion();
        ctx.saveDraftSoon();
        ctx.updateSend();
      }
    }
    if (action === "attach-menu") {
      ctx.showPopup(appState.popup === "attach" ? null : "attach");
      if (appState.popup === "attach") required<HTMLButtonElement>("#attach-menu button").focus();
    }
    if (action === "skills-menu") {
      const filter = required<HTMLInputElement>("#filter-skills");
      if (appState.popup !== "skills") filter.value = "";
      ctx.showPopup(appState.popup === "skills" ? null : "skills");
      if (appState.popup === "skills") filter.focus();
    }
    if (action === "attach-file" || action === "paste-image" || action === "paste-text") {
      ctx.showPopup(null);
      await ctx.attachFrom(action);
    }
    if (action === "preview-attachment" && id) {
      await ctx.openAttachmentPreview(id);
    }
    if (action === "remove-attachment") {
      ctx.setSession(await ipc.removeAttachment(id));
      ctx.dom.question.focus();
    }
    if (action === "clear-command") ctx.clearActiveCommand();
    if (action === "use-command" && id) {
      const cmd = appState.commands.find((entry) => entry.id === id && entry.enabled);
      if (cmd) ctx.useCommand(cmd);
    }
    if (action === "clear-skill") {
      appState.chosenSkill = undefined;
      appState.referenceNames = [];
      ctx.renderComposer();
      ctx.dom.question.focus();
    }
    if (action === "choose-skill") {
      const skill = appState.skills.find((entry) => entry.name === id && entry.enabled);
      if (skill) ctx.useSkill(skill);
    }
    if (action === "latest") ctx.toggleFollow();
    if (action === "read-answer") ctx.toggleReading();
    if (action === "edit-question" || action === "export-exchange" || action === "regenerate") {
      const turn = appState.session.turns.find((entry) => entry.id === id);
      if (!turn) return;
      if (action === "edit-question") await editQuestion(ctx, turn);
      else if (action === "export-exchange") await exportExchange(turn);
      else await regenerate(ctx, turn);
    }
    if (action === "stop") {
      ctx.setSession(await ipc.stop());
      if (document.activeElement === document.body || document.activeElement === element) ctx.dom.question.focus();
    }
    if (action === "retry" || action === "retry-no-search") {
      ctx.setSession(await ipc.retry(action === "retry-no-search"));
      if (document.activeElement === document.body || document.activeElement === element) ctx.dom.question.focus();
    }
    if (action === "copy" || action === "copy-code") {
      const value = action === "copy"
        ? appState.session.turns.find((turn) => turn.id === id)?.answer
        : element.closest(".code-block")?.querySelector("code")?.textContent;
      if (value) {
        await ipc.copyText(value);
        ctx.probeClipboardSoon();
        flashCopied(element);
      }
    }
    if (action === "citation") await ipc.openCitation(element.dataset.turn, id);
  }

  function bind() {
    ctx.dom.root.addEventListener("click", (event) => {
      const button = (event.target as HTMLElement).closest<HTMLElement>("[data-action]");
      if (button?.dataset.action) {
        event.preventDefault();
        void task(() => handleAction(button.dataset.action!, button));
      } else if (
        appState.popup
        && !(event.target as HTMLElement).closest(".popover")
        && !(appState.popup === "command" && event.target === ctx.dom.question)
      ) {
        ctx.showPopup(null);
      }
    });

    ctx.dom.root.addEventListener("change", (event) => {
      const input = event.target as HTMLInputElement | HTMLSelectElement;
      if (input.id === "profile") {
        const id = input.value;
        void task(() => ctx.switchProfile(id));
      }
      if (input instanceof HTMLInputElement && input.dataset.reference) {
        appState.referenceNames = input.checked
          ? [...appState.referenceNames, input.dataset.reference]
          : appState.referenceNames.filter((name) => name !== input.dataset.reference);
        ctx.renderComposer();
      }
    });

    window.addEventListener("resize", () => {
      ctx.sizeQuestion();
      ctx.positionPopup();
    });

    window.addEventListener("pointerup", (event) => {
      ctx.handleCallPointerEnd(event.pointerId);
      ctx.handleDictationPointerUp(event.pointerId);
    });

    window.addEventListener("pointercancel", (event) => {
      ctx.handleCallPointerEnd(event.pointerId);
      ctx.handleDictationPointerCancel(event.pointerId);
    });

    document.addEventListener("keydown", (event) => {
      if (event.isComposing) return;
      if (isTauri() && !ctx.isRecordingShortcut()) {
        const lowerKey = event.key.toLowerCase();
        const isReload = event.key === "F5"
          || ((event.ctrlKey || event.metaKey) && !event.altKey && lowerKey === "r");
        const isPrint = (event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey && lowerKey === "p";
        const isCaretBrowsing = event.key === "F7" && !event.ctrlKey && !event.metaKey && !event.altKey;
        const isHistoryNav = event.altKey && !event.ctrlKey && !event.metaKey
          && (event.key === "ArrowLeft" || event.key === "ArrowRight");
        if (isReload || isPrint || isCaretBrowsing || isHistoryNav) {
          // Suppress browser/WebView2 defaults that would discard the temporary session or open print/caret chrome.
          event.preventDefault();
          return;
        }
      }
      if (
        isTauri()
        && !ctx.isRecordingShortcut()
        && !event.repeat
        && performance.now() - appState.lastRevealedAt > 200
        && matchesGlobalShortcut(event, appState.shortcut)
      ) {
        event.preventDefault();
        void task(() => ctx.hidePanel());
        return;
      }
      const openDialogs = document.querySelectorAll("dialog[open]");
      if (((event.key === "F1" && !event.ctrlKey && !event.metaKey && !event.shiftKey)
        || (event.key === "?" && (event.ctrlKey || event.metaKey))) && !event.altKey
        && !ctx.isRecordingShortcut() && (!openDialogs.length || (openDialogs.length === 1 && ctx.dom.settingsDialog.open))) {
        event.preventDefault();
        if (!event.repeat) {
          ctx.showPopup(null);
          void task(() => showGuide("shortcuts"));
        }
        return;
      }
      if (openDialogs.length) {
        if (
          openDialogs.length === 1 && ctx.dom.settingsDialog.open && !ctx.isRecordingShortcut()
          && (event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey
          && !event.repeat && event.key === ","
        ) {
          event.preventDefault();
          void ctx.requestCloseSettings();
        }
        return;
      }
      // The @ and / listboxes take arrows, Enter, Tab and Esc before anything else (Enter-to-send included).
      if (ctx.handleCommandKeydown(event)) return;
      if (event.key === "F6" && !event.altKey && !event.metaKey && !event.ctrlKey && !required("#read-answer").hidden) {
        event.preventDefault();
        if (!event.repeat) ctx.toggleReading();
        return;
      }
      if (
        appState.dictationSession
        && appState.dictationSession.trigger === "keyboard"
        && appState.settings.audio.dictation_shortcut === "right_ctrl"
        && (appState.dictationSession.interaction === "ptt" || appState.dictationSession.interaction === "pending")
        && !MODIFIER_CODES.has(event.code)
        && event.key !== "Escape"
      ) {
        // User pressed Right Ctrl + another key (e.g. Right Ctrl+C) — abort PTT silently and allow the shortcut
        void ctx.releaseDictationSession("silent_cancel");
      }
      if (event.key === "Escape") {
        event.preventDefault();
        if (event.repeat) return;
        if (closePopupWithFocus() || ctx.leaveReading()) {
          // Focus restored to the triggering control or the draft.
        } else if (appState.dictationSession || appState.voice.mode === "dictation") {
          void task(() => ctx.releaseDictationSession("cancel"));
        } else if (appState.voice.mode === "read_aloud") {
          void task(() => ctx.stopReadAloud());
        } else if (appState.voice.mode === "call") {
          if (["speaking", "thinking", "tool_running"].includes(appState.voice.phase)) {
            void task(() => ctx.interruptVoiceCall());
          } else {
            void task(() => ctx.stopVoiceCallFlow());
          }
        } else {
          void task(() => ctx.hidePanel());
        }
      }
      if (
        matchesDictationKeyDown(event, appState.settings.audio.dictation_shortcut)
        && !ctx.isOtherEditable(event.target)
      ) {
        event.preventDefault();
        if (event.repeat) return;
        ctx.leaveReading();
        if (
          appState.dictationSession?.interaction === "toggle"
          || appState.dictationSession?.interaction === "auto_stop"
          || (appState.voice.mode === "dictation" && appState.voice.phase === "recording" && !appState.dictationSession)
        ) {
          void task(() => ctx.releaseDictationSession("finish"));
        } else if (appState.voice.mode === "idle" && !appState.dictationSession && !appState.session.active_id) {
          void task(() => ctx.beginDictationSession("keyboard", appState.settings.audio.dictation_mode, null));
        }
        return;
      }
      if ((event.metaKey || event.ctrlKey) && event.shiftKey && !event.altKey && event.key.toLowerCase() === "l") {
        event.preventDefault();
        if (event.repeat) return;
        ctx.leaveReading();
        if (appState.voice.mode === "call") {
          void task(() => ctx.stopVoiceCallFlow());
        } else if (appState.voice.mode === "idle" && !appState.session.active_id) {
          void task(() => ctx.startVoiceCallFlow());
        }
        return;
      }
      if ((event.metaKey || event.ctrlKey) && event.shiftKey && !event.altKey && event.key.toLowerCase() === "m" && appState.voice.mode === "call") {
        event.preventDefault();
        if (event.repeat) return;
        void task(() => ctx.toggleVoiceMute());
        return;
      }
      if (
        event.code === "Space" && !event.ctrlKey && !event.metaKey && !event.altKey
        && appState.voice.mode === "call" && appState.voice.input_mode === "push_to_talk"
        && ctx.isCallSpacePttTarget(event.target)
      ) {
        ctx.handleSpacePttDown(event);
        return;
      }
      if ((event.metaKey || event.ctrlKey) && event.shiftKey && !event.altKey && event.key.toLowerCase() === "c") {
        const selection = window.getSelection()?.toString();
        if (!selection) {
          const latest = [...appState.session.turns].reverse().find((turn) => turn.state === "complete" && turn.answer.trim());
          if (latest) {
            event.preventDefault();
            if (!event.repeat) {
              void task(async () => {
                await ipc.copyText(latest.answer);
                ctx.probeClipboardSoon();
                setStatus(t("app.copied"));
              });
            }
            return;
          }
        }
      }
      if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "j"
        && (appState.launcher || appState.voice.mode === "call")) {
        event.preventDefault();
        if (!event.repeat) {
          void task(async () => {
            ctx.showPopup(null);
            await ctx.exitLauncher();
            if (appState.voice.mode === "call") return;
            ctx.sizeQuestion();
            ctx.dom.question.focus();
          });
        }
        return;
      }
      if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "n") {
        event.preventDefault();
        if (!event.repeat) void task(() => ctx.newChat());
        return;
      }
      if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "o"
        && !appState.session.active_id && !appState.pending) {
        event.preventDefault();
        if (!event.repeat) {
          ctx.leaveReading();
          void task(() => ctx.attachFrom("attach-file"));
        }
        return;
      }
      if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key === ",") {
        event.preventDefault();
        if (!event.repeat) ctx.showSettings();
        return;
      }
      if ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey && event.key === "."
        && (appState.session.active_id || appState.voice.mode === "read_aloud" || appState.voice.mode === "call")) {
        event.preventDefault();
        if (event.repeat) return;
        if (appState.voice.mode === "read_aloud") {
          void task(() => ctx.stopReadAloud());
        } else if (appState.voice.mode === "call") {
          void task(() => ctx.interruptVoiceCall());
        } else {
          void task(async () => {
            ctx.setSession(await ipc.stop());
            ctx.dom.question.focus();
          });
        }
        return;
      }
      if (event.key === "Enter" && !event.shiftKey && event.target === ctx.dom.question) {
        event.preventDefault();
        if (appState.dictationSession || appState.voice.mode === "dictation") {
          if (appState.voice.phase === "recording" || appState.dictationSession) {
            void task(() => ctx.releaseDictationSession("finish"));
          }
          return;
        }
        if (appState.session.active_id) setStatus(t("error.turn_active"));
        else void ctx.submit();
      }
      ctx.handlePopupKeydown(event);
      if (
        !event.defaultPrevented
        && !event.repeat
        && (event.ctrlKey || event.metaKey)
        && !event.shiftKey
        && !event.altKey
        && event.key.toLowerCase() === "v"
        && !ctx.isOtherEditable(event.target)
      ) {
        const before = appState.pasteEvents;
        const text = ctx.dom.question.value;
        const inComposer = document.activeElement === ctx.dom.question;
        window.setTimeout(() => {
          // WebKitGTK frequently omits the DOM paste event for image-only clipboards or non-input focus.
          if (appState.pasteEvents === before && ctx.dom.question.value === text && !document.querySelector("dialog[open]")) {
            void ctx.importPastedImage(undefined, !inComposer);
          }
        }, 70);
      }
    });

    document.addEventListener("keyup", (event) => {
      if (event.code === "Space" && (appState.spacePttHeld || appState.spacePttConsumed)) {
        ctx.handleSpacePttUp(event);
      }
      const cur = appState.dictationSession;
      if (cur && cur.trigger === "keyboard" && matchesDictationKeyUp(event, appState.settings.audio.dictation_shortcut)) {
        const heldMs = performance.now() - cur.startedAt;
        if (cur.interaction === "pending") {
          ctx.lockHybridToToggle();
        } else if (cur.interaction === "ptt") {
          if (heldMs < PTT_MIN_HOLD_MS) void task(() => ctx.releaseDictationSession("short_tap_cancel"));
          else void task(() => ctx.releaseDictationSession("finish"));
        }
      }
    });

    window.addEventListener("blur", () => {
      ctx.handleCallBlur();
      ctx.handleDictationBlur();
    });
  }

  return { bind };
}
