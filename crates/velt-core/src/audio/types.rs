use super::{CallEngine, DictationMode, FishTtsModel, VoiceInputMode};
use crate::locale::Message;
use serde::{Deserialize, Serialize};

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
    /// Engine captured at connection time. Settings may change mid-call.
    #[serde(skip_serializing_if = "CallEngine::is_cascade")]
    pub call_engine: CallEngine,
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
