import { required } from "../lib/dom";
import { appState, currentProfile } from "../state/store";
import type { AppContext } from "../features/context";
import { fitLauncher, growToPanel, shrinkToLauncher } from "./window";

/** The panel's 1 px frame, above and below the dock. */
const FRAME = 2;

/**
 * Quick entry: with an empty session the global shortcut shows the same window as a one-row launcher.
 * Sending (or anything that needs room: settings, menus, dialogs, a call) grows it back into the panel.
 * Opening the app itself (the tray, a launch) shows the panel, not the launcher.
 */
export function createLauncher(ctx: AppContext) {
  function dockHeight() {
    return Math.ceil(required(".composer-wrap").getBoundingClientRect().height) + FRAME;
  }

  function eligible() {
    return !appState.session.turns.length
      && Boolean(currentProfile())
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
    if (appState.launcher) void fitLauncher(height + FRAME);
  }

  /** Zoom changes how many window pixels the dock needs, often without changing its CSS height. */
  function onViewportResize() {
    if (appState.launcher) void fitLauncher(dockHeight());
  }

  return { enter, exit, openPanel, eligible, onDockHeight, onViewportResize };
}
