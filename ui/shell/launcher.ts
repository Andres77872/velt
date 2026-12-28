import { escape, icon, required } from "../lib/dom";
import { t } from "../lib/i18n";
import { appState, currentProfile } from "../state/store";
import type { AppContext } from "../features/context";
import { fitLauncher, growToPanel, shrinkToLauncher } from "./window";

/** The panel's 1 px frame, above and below the dock. */
const FRAME = 2;

/**
 * Quick entry: with an empty session the global shortcut shows the same window as a one-row launcher.
 * A call uses its own compact height. Settings and dialogs grow either view back into the panel.
 * Opening the app itself (the tray, a launch) shows the panel, not the launcher.
 */
export function createLauncher(ctx: AppContext) {
  const panel = ctx.dom.panelRoot;
  const callView = required<HTMLButtonElement>("#voice-view-btn");
  let compactCall = false;
  let inCall = false;

  function dockHeight() {
    const bar = compactCall ? required(".bar").getBoundingClientRect().height : 0;
    return Math.ceil(required(".composer-wrap").getBoundingClientRect().height + bar) + FRAME;
  }

  function labelCallView() {
    const label = t(compactCall ? "voice.call_transcript" : "voice.call_compact");
    if (callView.title === label) return;
    callView.title = label;
    callView.setAttribute("aria-label", label);
    callView.setAttribute("aria-expanded", String(!compactCall));
    callView.innerHTML = `${icon(compactCall ? "messages-square" : "minimize-2")}<span>${escape(label)}</span>`;
  }

  // One native window, one conversation and one capture stream across both views.
  async function setCompactCall(compact: boolean) {
    compactCall = compact;
    panel.classList.toggle("compact-call", compact);
    labelCallView();
    ctx.renderFeed(true);
    if (compact) await shrinkToLauncher(dockHeight());
    else {
      await growToPanel();
      ctx.renderFeed(true);
    }
  }

  callView.addEventListener("click", () => { void setCompactCall(!compactCall); });

  function syncCall() {
    const active = appState.voice.mode === "call";
    if (active === inCall) {
      if (active) labelCallView();
      return;
    }
    inCall = active;
    callView.hidden = !active;
    panel.classList.toggle("in-call", active);
    if (active) {
      appState.launcher = false;
      void setCompactCall(!document.querySelector("dialog[open]"));
    } else if (compactCall) {
      void setCompactCall(false);
    } else {
      ctx.renderFeed(true);
    }
  }

  function eligible() {
    return !appState.session.turns.length
      && Boolean(currentProfile())
      && !appState.startingVoiceCall
      && appState.voice.mode === "idle"
      && !appState.dictationSession
      && !document.querySelector("dialog[open]");
  }

  async function enter() {
    if (appState.launcher || !eligible()) return;
    appState.launcher = true;
    ctx.showPopup(null);
    ctx.renderFeed();
    ctx.renderComposer();
    // The field still has the height it was given in the panel's layout; no resize event fixes that
    // while the window is hidden, and the window is sized from this measurement.
    ctx.sizeQuestion();
    await shrinkToLauncher(dockHeight());
  }

  async function exit() {
    if (compactCall) return setCompactCall(false);
    if (!appState.launcher) return;
    appState.launcher = false;
    await growToPanel();
    ctx.renderFeed();
    ctx.renderComposer();
  }

  /**
   * A reveal that asks for the panel (tray, launch) while the hidden window waits as a launcher.
   * The layout switches first, because the request arrives just before the window is shown.
   */
  async function openPanel() {
    if (!appState.launcher) return;
    appState.launcher = false;
    ctx.renderFeed();
    ctx.renderComposer();
    await growToPanel();
  }

  function onDockHeight(height: number) {
    if (compactCall) void fitLauncher(dockHeight());
    else if (appState.launcher) void fitLauncher(height + FRAME);
  }

  /** Zoom changes how many window pixels the dock needs, often without changing its CSS height. */
  function onViewportResize() {
    if (appState.launcher || compactCall) void fitLauncher(dockHeight());
  }

  return { enter, exit, openPanel, eligible, onDockHeight, onViewportResize, syncCall };
}
