use super::{
    DEFAULT_DICTATION_SILENCE_MS, MAX_DICTATION_SILENCE_MS, MIN_DICTATION_SILENCE_MS,
    sanitize_label,
};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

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
pub enum CallEngine {
    #[default]
    Cascade,
    Live3,
}

impl CallEngine {
    pub(crate) fn is_cascade(&self) -> bool {
        *self == Self::Cascade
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
    /// Use the microphone button without taking over a keyboard shortcut.
    Disabled,
    /// Ctrl+Shift+Space (Cmd+Shift+Space on macOS). On Linux this is also the default global
    /// shortcut, which takes the key before the panel sees it.
    PrimaryShiftSpace,
    /// Ctrl+Shift+V (Cmd+Shift+V on macOS).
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
    #[serde(skip_serializing_if = "CallEngine::is_cascade")]
    pub call_engine: CallEngine,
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
            call_engine: CallEngine::default(),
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
