import { emit, listen, TauriEvent } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { Event, Opening, Shortcut, UpdateSnapshot, VoiceEvent } from "../types";

export interface DesktopEventHandlers {
  onAssistantEvent: (event: Event) => void;
  onVoiceEvent: (event: VoiceEvent) => void;
  onUpdateState: (snapshot: UpdateSnapshot) => void;
  onOpenSettingsUpdates: () => void;
  onRequestUpdateRestart: () => void;
  onShortcutStatus: (shortcut: Shortcut) => void;
  onPanelRevealed: (opening: Opening) => void;
  onPanelHidden: () => void;
  onWindowFocused: () => void;
  onBlurHide: () => void;
  onDragHover: (active: boolean) => void;
  onDragDrop: (paths: string[]) => void;
}

/** Answers a "panel-revealed" that asked for the panel: a hidden window is shown once this arrives. */
export function announcePanelReady(): Promise<void> {
  return emit("panel-ready");
}

export async function subscribeDesktopEvents(handlers: DesktopEventHandlers): Promise<void> {
  await listen<Event>("assistant-event", ({ payload }) => handlers.onAssistantEvent(payload));
  await listen<VoiceEvent>("voice-event", ({ payload }) => handlers.onVoiceEvent(payload));
  await listen<UpdateSnapshot>("update-state", ({ payload }) => handlers.onUpdateState(payload));
  await listen("open-settings-updates", () => handlers.onOpenSettingsUpdates());
  await listen("request-update-restart", () => handlers.onRequestUpdateRestart());
  await listen<Shortcut>("shortcut-status", ({ payload }) => handlers.onShortcutStatus(payload));
  await listen<Opening>("panel-revealed", ({ payload }) => handlers.onPanelRevealed(payload));
  await listen("panel-hidden", () => handlers.onPanelHidden());
  await listen(TauriEvent.WINDOW_FOCUS, () => handlers.onWindowFocused());
  await listen("panel-blur-hide", () => handlers.onBlurHide());
  await getCurrentWebview().onDragDropEvent((event) => {
    const payload = event.payload;
    if (document.querySelector("dialog[open]")) {
      handlers.onDragHover(false);
      return;
    }
    if (payload.type === "enter" || payload.type === "over") {
      handlers.onDragHover(true);
    } else if (payload.type === "leave") {
      handlers.onDragHover(false);
    } else if (payload.type === "drop") {
      handlers.onDragHover(false);
      if (payload.paths.length) handlers.onDragDrop(payload.paths);
    }
  });
}
