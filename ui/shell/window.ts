import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";

const PANEL_MIN = { width: 420, height: 350 };
const PANEL_DEFAULT = { width: 704, height: 520 };

let compact = false;
let panelSize = { ...PANEL_DEFAULT };
let queue: Promise<void> = Promise.resolve();

/** Native window calls run one after another so a grow never races a shrink. */
function serial(work: () => Promise<void>): Promise<void> {
  queue = queue.then(work, work).catch(() => {});
  return queue;
}

/**
 * Shrinks the window to the launcher height. The launcher is shorter than the panel's minimum size,
 * so the minimum is lowered first; the panel size is remembered to grow back to.
 */
export function shrinkToLauncher(height: number): Promise<void> {
  return serial(async () => {
    if (!isTauri()) return;
    const win = getCurrentWindow();
    if (!compact) {
      const [size, scale] = await Promise.all([win.innerSize(), win.scaleFactor()]);
      const logical = size.toLogical(scale);
      if (logical.height >= PANEL_MIN.height) {
        panelSize = { width: Math.round(logical.width), height: Math.round(logical.height) };
      }
    }
    compact = true;
    await win.setResizable(false);
    await win.setMinSize(new LogicalSize(PANEL_MIN.width, height));
    await win.setSize(new LogicalSize(panelSize.width, height));
  });
}

/** Follows the launcher's content height (chips, banners, the dictation bar). */
export function fitLauncher(height: number): Promise<void> {
  return serial(async () => {
    if (!isTauri() || !compact) return;
    const win = getCurrentWindow();
    await win.setMinSize(new LogicalSize(PANEL_MIN.width, height));
    await win.setSize(new LogicalSize(panelSize.width, height));
  });
}

/** Grows back to the last panel size in one native resize (no animated resize: it would jump). */
export function growToPanel(): Promise<void> {
  return serial(async () => {
    if (!isTauri() || !compact) return;
    compact = false;
    const win = getCurrentWindow();
    await win.setSize(new LogicalSize(panelSize.width, panelSize.height));
    await win.setMinSize(new LogicalSize(PANEL_MIN.width, PANEL_MIN.height));
    await win.setResizable(true);
  });
}
