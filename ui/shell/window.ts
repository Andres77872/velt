import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { isMac, isWindows } from "../lib/dom";

const PANEL_MIN = { width: 420, height: 350 };
const PANEL_DEFAULT = { width: 704, height: 520 };

/**
 * How the launcher is kept from being resized by hand. Making a GTK window non-resizable snaps one
 * that has been on screen back to its configured size, and it then ignores size requests, so on
 * Linux the launcher is held with equal minimum and maximum sizes instead and stays "resizable"
 * (measured in docs/fast_view/07-phase-0-results.md). Other platforms keep the non-resizable window.
 */
const HOLD_WITH_LIMITS = !isMac() && !isWindows();

let compact = false;
let panelSize = { ...PANEL_DEFAULT };
/** The launcher height the window was last given, in window pixels; 0 while it is the panel. */
let held = 0;
let queue: Promise<void> = Promise.resolve();

/** Native window calls run one after another so a grow never races a shrink. */
function serial(work: () => Promise<void>): Promise<void> {
  queue = queue.then(work, work).catch(() => {});
  return queue;
}

/**
 * Window pixels for a height measured in the page. Webview zoom (Ctrl +/-) makes a CSS pixel larger
 * than a window pixel, so a window sized to the CSS height would cut the launcher off. The launcher
 * is as wide as the panel, which gives the factor; before the first show there is no viewport yet.
 */
function windowHeight(cssHeight: number): number {
  const viewport = window.innerWidth;
  const zoom = viewport > 0 ? panelSize.width / viewport : 1;
  return Math.ceil(cssHeight * zoom);
}

async function hold(height: number, lock: boolean) {
  const win = getCurrentWindow();
  const size = new LogicalSize(panelSize.width, height);
  if (HOLD_WITH_LIMITS) {
    // The old maximum goes first: a taller launcher would otherwise ask for a minimum above it.
    await win.setMaxSize(null);
    await win.setMinSize(size);
    await win.setMaxSize(size);
  } else {
    if (lock) await win.setResizable(false);
    await win.setMinSize(new LogicalSize(PANEL_MIN.width, height));
  }
  await win.setSize(size);
  held = height;
}

/**
 * Shrinks the window to the launcher height (CSS pixels). The launcher is shorter than the panel's
 * minimum size, so the minimum is lowered first; the panel size is remembered to grow back to.
 */
export function shrinkToLauncher(cssHeight: number): Promise<void> {
  return serial(async () => {
    if (!isTauri()) return;
    if (!compact) {
      const win = getCurrentWindow();
      const [size, scale] = await Promise.all([win.innerSize(), win.scaleFactor()]);
      const logical = size.toLogical(scale);
      if (logical.height >= PANEL_MIN.height) {
        panelSize = { width: Math.round(logical.width), height: Math.round(logical.height) };
      }
    }
    compact = true;
    await hold(windowHeight(cssHeight), true);
  });
}

/** Follows the launcher's content height (chips, banners, the dictation bar) and the zoom. */
export function fitLauncher(cssHeight: number): Promise<void> {
  return serial(async () => {
    if (!isTauri() || !compact) return;
    const height = windowHeight(cssHeight);
    if (height !== held) await hold(height, false);
  });
}

/** Grows back to the last panel size in one native resize (no animated resize: it would jump). */
export function growToPanel(): Promise<void> {
  return serial(async () => {
    if (!isTauri() || !compact) return;
    compact = false;
    held = 0;
    const win = getCurrentWindow();
    if (HOLD_WITH_LIMITS) await win.setMaxSize(null);
    await win.setSize(new LogicalSize(panelSize.width, panelSize.height));
    await win.setMinSize(new LogicalSize(PANEL_MIN.width, PANEL_MIN.height));
    if (!HOLD_WITH_LIMITS) await win.setResizable(true);
  });
}
