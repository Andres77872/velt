import { Channel } from "@tauri-apps/api/core";
import { ipc } from "../../ipc/commands";
import { t } from "../../lib/i18n";
import { setStatus } from "../../shell/status";
import { appState } from "../../state/store";
import type { AppContext } from "../context";

export function createReadAloud(ctx: AppContext) {
  async function toggleReadAloud(turnId: string) {
    if (appState.voice.mode === "read_aloud" && appState.voice.turn_id === turnId) {
      appState.voice = await ipc.stopSpeech();
      ctx.renderVoiceChrome();
      return;
    }
    if (appState.settings.fish_audio_key_state === "missing") {
      setStatus(t("error.fish_key_missing"), true, "open-voice-settings");
      return;
    }
    const channel = new Channel<ArrayBuffer>();
    appState.voice = await ipc.speakTurn(turnId, channel);
    ctx.renderVoiceChrome();
  }

  async function toggleReadAloudPause() {
    appState.voice = await ipc.toggleSpeechPause();
    ctx.renderVoiceChrome();
  }

  async function stopReadAloud() {
    appState.voice = await ipc.stopSpeech();
    ctx.renderVoiceChrome();
  }

  return {
    toggleReadAloud,
    toggleReadAloudPause,
    stopReadAloud,
  };
}
