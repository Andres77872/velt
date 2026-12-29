pub mod filter;
pub mod fish;
mod settings;
#[cfg(test)]
mod tests;
mod types;
pub mod wav;

pub use settings::{
    AudioSettings, CallEngine, DictationMode, DictationShortcut, FishLatency, FishTtsModel,
    VoiceInputMode,
};
pub use types::{
    AudioDeviceInfo, AudioDevices, DictationResult, FishVoiceSummary, VoiceCatalogPage, VoiceEvent,
    VoiceMode, VoicePhase, VoiceSnapshot,
};

use crate::{Error, Result};
use reqwest::Client;
use std::time::Duration;

pub const CAPTURE_SAMPLE_RATE: u32 = 16_000;
pub const PLAYBACK_SAMPLE_RATE: u32 = 24_000;
pub const MAX_DICTATION_SECS: usize = 300;
pub const MAX_DICTATION_SAMPLES: usize = CAPTURE_SAMPLE_RATE as usize * MAX_DICTATION_SECS;
pub const DEFAULT_DICTATION_SILENCE_MS: u32 = 1800;
pub const MIN_DICTATION_SILENCE_MS: u32 = 800;
pub const MAX_DICTATION_SILENCE_MS: u32 = 5000;
pub const PTT_POST_ROLL_MS: u32 = 280;
pub const MAX_POST_ROLL_MS: u32 = 500;
pub const MAX_TTS_INPUT_BYTES: usize = 32 * 1024;
pub const VOICE_IDLE_TIMEOUT: Duration = Duration::from_secs(180);
pub const VOICE_MAX_SESSION: Duration = Duration::from_secs(1800);

pub const VOICE_CALL_PROMPT: &str = "\n\nVoice call mode is active — the user is asking a quick question by voice and will hear your reply spoken aloud:\n- Always reply in the exact same language the user just spoke.\n- Speak like a helpful, concise voice call assistant: answer directly in 2–4 short, natural sentences unless the user asks for more detail.\n- Write plain conversational speech without Markdown formatting (no **bold**, # headings, bullet lists, tables, or raw URLs) and without square-bracket tags like [S1], unless the user explicitly asks for code or written links.\n- If the user asks for code, put the code in a fenced block and give a brief one-sentence spoken explanation instead of reading code syntax aloud.\n- Do not use square brackets [ ] around ordinary words because square brackets are reserved by the voice engine.";

pub const EXPRESSIVE_CUES_PROMPT: &str = "\n- You may optionally include subtle Fish Audio voice direction cues in square brackets at the start of a sentence (for example [warmly] or [thoughtfully]) when it genuinely improves natural spoken delivery; keep them sparse.";

pub fn sanitize_label(raw: &str, max_chars: usize) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect()
}

pub fn audio_http_client() -> Result<Client> {
    Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| Error::message("error.network_start"))
}
