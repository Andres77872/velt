import { required } from "../lib/dom";
import { appState, currentProfile } from "../state/store";
import type { AppContext } from "../features/context";
import { fitLauncher, growToPanel, shrinkToLauncher } from "./window";

/** The panel's 1 px frame, above and below the dock. */
const FRAME = 2;

/**
 * Quick entry: with an empty session the global shortcut shows the same window as a one-row launcher.
 * Sending (or anything that needs room: settings, menus, dialogs, a call) grows it back into the panel.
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
    await shrinkToLauncher(dockHeight());
  }

  async function exit() {
    if (!appState.launcher) return;
    appState.launcher = false;
    await growToPanel();
    ctx.renderFeed();
    ctx.renderComposer();
  }

  function onDockHeight(height: number) {
    if (appState.launcher) void fitLauncher(height + FRAME);
  }

  return { enter, exit, eligible, onDockHeight };
}
