pub mod filter;
pub mod fish;
pub mod wav;

use crate::{Error, Result, locale::Message};
use reqwest::Client;
use serde::{Deserialize, Serialize};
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FishTtsModel {
    #[default]
    S3Pro,
    Drama3,
    S3ProFree,
}

impl FishTtsModel {
    pub const fn header_value(self) -> &'static str {
        match self {
            Self::S3Pro => "s3-pro",
            Self::Drama3 => "drama-3",
            Self::S3ProFree => "s3-pro-free",
        }
    }

    pub const fn label(self) -> &'static str {
        self.header_value()
    }

    pub const fn supports_sampling_tuning(self) -> bool {
        matches!(self, Self::Drama3)
    }

    pub const fn supports_low_latency(self) -> bool {
        !matches!(self, Self::S3ProFree)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FishLatency {
    #[default]
    Balanced,
    Low,
    Normal,
}

impl FishLatency {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Low => "low",
            Self::Normal => "normal",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceInputMode {
    #[default]
    HandsFree,
    PushToTalk,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DictationMode {
    #[default]
    Toggle,
    PushToTalk,
    Hybrid,
    AutoStop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DictationShortcut {
    #[default]
    PrimaryShiftV,
    CtrlSpace,
    AltSpace,
    RightCtrl,
    F8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AudioSettings {
    pub tts_model: FishTtsModel,
    pub tts_latency: FishLatency,
    pub voice_id: String,
    pub voice_name: String,
    pub tts_speed: f32,
    pub drama_temperature: f32,
    pub drama_top_p: f32,
    pub expressive_cues: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stt_language: Option<String>,
    pub dictation_mode: DictationMode,
    pub dictation_shortcut: DictationShortcut,
    pub dictation_silence_ms: u32,
    pub dictation_sounds: bool,
    pub auto_send_dictation: bool,
    pub voice_input_mode: VoiceInputMode,
    pub echo_cancellation: bool,
    pub barge_in: bool,
    pub stop_mic_on_hide: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_device: Option<String>,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            tts_model: FishTtsModel::S3Pro,
            tts_latency: FishLatency::Balanced,
            voice_id: String::new(),
            voice_name: String::new(),
            tts_speed: 1.0,
            drama_temperature: 0.7,
            drama_top_p: 0.7,
            expressive_cues: false,
            stt_language: None,
            dictation_mode: DictationMode::Toggle,
            dictation_shortcut: DictationShortcut::PrimaryShiftV,
            dictation_silence_ms: DEFAULT_DICTATION_SILENCE_MS,
            dictation_sounds: true,
            auto_send_dictation: false,
            voice_input_mode: VoiceInputMode::HandsFree,
            echo_cancellation: true,
            barge_in: true,
            stop_mic_on_hide: true,
            input_device: None,
            output_device: None,
        }
    }
}

impl AudioSettings {
    pub fn normalize(&mut self) -> Result<()> {
        self.voice_id = self.voice_id.trim().to_owned();
        if self.voice_id.len() > 128
            || self
                .voice_id
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(Error::message("error.voice_id_invalid"));
        }
        self.voice_name = sanitize_label(&self.voice_name, 128);
        if self.voice_id.is_empty() {
            self.voice_name.clear();
        }
        if !self.tts_speed.is_finite() {
            self.tts_speed = 1.0;
        }
        self.tts_speed = self.tts_speed.clamp(0.7, 1.5);
        if !self.drama_temperature.is_finite() {
            self.drama_temperature = 0.7;
        }
        self.drama_temperature = self.drama_temperature.clamp(0.0, 1.0);
        if !self.drama_top_p.is_finite() {
            self.drama_top_p = 0.7;
        }
        self.drama_top_p = self.drama_top_p.clamp(0.0, 1.0);
        if !self.tts_model.supports_low_latency() && self.tts_latency == FishLatency::Low {
            self.tts_latency = FishLatency::Balanced;
        }
        self.dictation_silence_ms = self
            .dictation_silence_ms
            .clamp(MIN_DICTATION_SILENCE_MS, MAX_DICTATION_SILENCE_MS);
        self.stt_language = self
            .stt_language
            .take()
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 16
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            });
        self.input_device = self
            .input_device
            .take()
            .map(|value| sanitize_label(&value, 256))
            .filter(|value| !value.is_empty());
        self.output_device = self
            .output_device
            .take()
            .map(|value| sanitize_label(&value, 256))
            .filter(|value| !value.is_empty());
        Ok(())
    }

    pub fn effective_latency(&self) -> FishLatency {
        if !self.tts_model.supports_low_latency() && self.tts_latency == FishLatency::Low {
            FishLatency::Balanced
        } else {
            self.tts_latency
        }
    }
}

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FishVoiceSummary {
    pub id: String,
    pub title: String,
    pub description: String,
    pub languages: Vec<String>,
    pub licensed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceCatalogPage {
    pub items: Vec<FishVoiceSummary>,
    pub total: u64,
    pub page: u32,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDevices {
    pub inputs: Vec<AudioDeviceInfo>,
    pub outputs: Vec<AudioDeviceInfo>,
    pub permission_denied: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceMode {
    #[default]
    Idle,
    Dictation,
    ReadAloud,
    Call,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoicePhase {
    #[default]
    Idle,
    Connecting,
    Recording,
    Listening,
    Transcribing,
    Thinking,
    ToolRunning,
    Loading,
    Speaking,
    Paused,
    Muted,
    Error,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct VoiceSnapshot {
    pub mode: VoiceMode,
    pub phase: VoicePhase,
    pub model: FishTtsModel,
    pub input_mode: VoiceInputMode,
    pub dictation_mode: DictationMode,
    pub turn_id: Option<String>,
    pub mic_active: bool,
    pub muted: bool,
    pub ptt_active: bool,
    pub status: Option<Message>,
    pub error: Option<Message>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VoiceEvent {
    State {
        snapshot: VoiceSnapshot,
    },
    LiveCaption {
        text: String,
        is_final: bool,
    },
    DictationComplete {
        text: String,
        auto_send: bool,
    },
    DictationCancelled {
        reason: Option<Message>,
    },
    MicTestEnded {
        error: Option<Message>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct DictationResult {
    pub text: String,
    pub auto_send: bool,
    pub cancelled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_normalize_clamps_bounds_and_free_latency() {
        let mut s = AudioSettings {
            tts_model: FishTtsModel::S3ProFree,
            tts_latency: FishLatency::Low,
            voice_id: "  abc123  ".into(),
            voice_name: " Warm\nVoice ".into(),
            tts_speed: 3.0,
            drama_temperature: -0.5,
            drama_top_p: 2.0,
            stt_language: Some(" ES ".into()),
            dictation_silence_ms: 99_999,
            ..AudioSettings::default()
        };
        s.normalize().unwrap();
        assert_eq!(s.tts_latency, FishLatency::Balanced);
        assert_eq!(s.voice_id, "abc123");
        assert_eq!(s.voice_name, "WarmVoice");
        assert_eq!(s.tts_speed, 1.5);
        assert_eq!(s.drama_temperature, 0.0);
        assert_eq!(s.drama_top_p, 1.0);
        assert_eq!(s.stt_language.as_deref(), Some("es"));
        assert_eq!(s.dictation_silence_ms, MAX_DICTATION_SILENCE_MS);
    }

    #[test]
    fn legacy_audio_settings_json_deserializes_with_dictation_defaults() {
        let legacy = serde_json::json!({
            "tts_model": "s3-pro",
            "auto_send_dictation": true,
            "voice_input_mode": "push_to_talk"
        });
        let mut parsed: AudioSettings = serde_json::from_value(legacy).unwrap();
        parsed.normalize().unwrap();
        assert_eq!(parsed.dictation_mode, DictationMode::Toggle);
        assert_eq!(parsed.dictation_shortcut, DictationShortcut::PrimaryShiftV);
        assert_eq!(parsed.dictation_silence_ms, DEFAULT_DICTATION_SILENCE_MS);
        assert!(parsed.dictation_sounds);
        assert!(parsed.auto_send_dictation);
        assert_eq!(parsed.voice_input_mode, VoiceInputMode::PushToTalk);
    }

    #[test]
    fn dictation_modes_and_shortcuts_round_trip_json() {
        for mode in [
            DictationMode::Toggle,
            DictationMode::PushToTalk,
            DictationMode::Hybrid,
            DictationMode::AutoStop,
        ] {
            for shortcut in [
                DictationShortcut::PrimaryShiftV,
                DictationShortcut::CtrlSpace,
                DictationShortcut::AltSpace,
                DictationShortcut::RightCtrl,
                DictationShortcut::F8,
            ] {
                let mut s = AudioSettings {
                    dictation_mode: mode,
                    dictation_shortcut: shortcut,
                    dictation_silence_ms: 200,
                    dictation_sounds: false,
                    ..AudioSettings::default()
                };
                s.normalize().unwrap();
                assert_eq!(s.dictation_silence_ms, MIN_DICTATION_SILENCE_MS);
                let json = serde_json::to_string(&s).unwrap();
                let back: AudioSettings = serde_json::from_str(&json).unwrap();
                assert_eq!(back, s);
            }
        }
    }

    #[test]
    fn settings_reject_invalid_voice_id_with_whitespace() {
        let mut s = AudioSettings {
            voice_id: "bad id".into(),
            ..AudioSettings::default()
        };
        assert_eq!(s.normalize().unwrap_err().0.key, "error.voice_id_invalid");
    }

    #[test]
    fn voice_event_mic_test_ended_serializes_tagged_snake_case() {
        let clean = serde_json::to_value(VoiceEvent::MicTestEnded { error: None }).unwrap();
        assert_eq!(clean["kind"], "mic_test_ended");
        assert!(clean["error"].is_null());

        let failed = serde_json::to_value(VoiceEvent::MicTestEnded {
            error: Some(Message::new("error.audio_device")),
        })
        .unwrap();
        assert_eq!(failed["kind"], "mic_test_ended");
        assert_eq!(failed["error"]["key"], "error.audio_device");
    }
}
