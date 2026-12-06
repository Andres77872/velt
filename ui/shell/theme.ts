import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { Appearance } from "../types";

const lightQuery = window.matchMedia("(prefers-color-scheme: light)");
let current: Appearance | null = null;

/** Paints the native window with the resolved --surface so a light window never flashes dark (and back). */
function syncNativeWindow() {
  const surface = getComputedStyle(document.documentElement).getPropertyValue("--surface").trim();
  if (isTauri()) {
    const win = getCurrentWindow();
    void win.setTheme(current === "system" ? null : current).catch(() => {});
    if (surface) void win.setBackgroundColor(surface).catch(() => {});
  }
  for (const meta of document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]')) {
    meta.dataset.original ??= meta.content;
    meta.content = current === "system" ? meta.dataset.original : surface;
  }
}

/** System follows prefers-color-scheme (no data-theme); Light and Dark force a theme. */
export function applyAppearance(appearance: Appearance | undefined) {
  const next = appearance ?? "system";
  if (next === current) return;
  current = next;
  const root = document.documentElement;
  if (current === "system") root.removeAttribute("data-theme");
  else root.dataset.theme = current;
  syncNativeWindow();
}

lightQuery.addEventListener("change", () => {
  if (current === "system") syncNativeWindow();
});
