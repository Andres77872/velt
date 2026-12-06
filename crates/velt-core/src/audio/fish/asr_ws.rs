use super::{
    FISH_ASR_AUTO_SILENCE_TIMEOUT_MS, FISH_ASR_REALTIME_MODEL, FISH_ASR_WS_URL, FishWsStream,
    map_ws_error, ws_request,
};
use crate::{
    Error, Result,
    audio::{CAPTURE_SAMPLE_RATE, filter::clean_asr_text},
};
use futures_util::SinkExt;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message as WsMessage};

#[derive(Serialize)]
struct AsrConfigAudio {
    format: &'static str,
    sample_rate: u32,
    channels: u8,
}

#[derive(Serialize)]
struct AsrTurnDetection {
    mode: &'static str,
    eager: bool,
    silence_timeout_ms: u32,
}

#[derive(Serialize)]
struct AsrResultsConfig {
    drafts: bool,
    ignore_timestamps: bool,
    diarize: bool,
    tag_audio_events: bool,
}

#[derive(Serialize)]
struct AsrConfigMsg {
    #[serde(rename = "type")]
    kind: &'static str,
    audio: AsrConfigAudio,
    turn_detection: AsrTurnDetection,
    results: AsrResultsConfig,
}

#[derive(Serialize)]
struct AsrAudioMsg<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(with = "serde_bytes")]
    data: &'a [u8],
}

#[derive(Serialize)]
struct AsrSimpleMsg {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct AsrAgentSpeakingMsg {
    #[serde(rename = "type")]
    kind: &'static str,
    speaking: bool,
}

#[derive(Debug, Clone)]
pub enum AsrRealtimeEvent {
    SessionStarted,
    Configured,
    SpeechStart,
    UserTurnTaken,
    Draft { text: String },
    EagerEndOfTurn { text: String },
    TurnResumed,
    Committed { text: String, user_turn: bool },
    SessionDone,
    Error { message: String, recoverable: bool },
    Other,
}

#[derive(Deserialize)]
struct RawAsrServerMsg {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: String,
    #[serde(default = "default_true")]
    user_turn: bool,
    #[serde(default)]
    turn_kind: Option<String>,
    #[serde(default)]
    message: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    recoverable: bool,
}

const fn default_true() -> bool {
    true
}

pub fn encode_asr_config(manual_ptt: bool) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(&AsrConfigMsg {
        kind: "config",
        audio: AsrConfigAudio {
            format: "pcm_s16le",
            sample_rate: CAPTURE_SAMPLE_RATE,
            channels: 1,
        },
        turn_detection: AsrTurnDetection {
            mode: if manual_ptt { "manual" } else { "auto" },
            eager: !manual_ptt,
            silence_timeout_ms: if manual_ptt {
                60_000
            } else {
                FISH_ASR_AUTO_SILENCE_TIMEOUT_MS
            },
        },
        results: AsrResultsConfig {
            drafts: true,
            ignore_timestamps: true,
            diarize: false,
            tag_audio_events: false,
        },
    })
    .map_err(|_| Error::message("error.audio_prepare"))
}

pub fn encode_asr_audio(pcm_bytes: &[u8]) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(&AsrAudioMsg {
        kind: "audio",
        data: pcm_bytes,
    })
    .map_err(|_| Error::message("error.audio_prepare"))
}

pub fn encode_asr_control(kind: &'static str) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(&AsrSimpleMsg { kind })
        .map_err(|_| Error::message("error.audio_prepare"))
}

pub fn encode_asr_agent_speaking(speaking: bool) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(&AsrAgentSpeakingMsg {
        kind: "agent_speaking",
        speaking,
    })
    .map_err(|_| Error::message("error.audio_prepare"))
}

pub fn decode_asr_server_frame(bytes: &[u8]) -> Result<AsrRealtimeEvent> {
    let raw: RawAsrServerMsg =
        rmp_serde::from_slice(bytes).map_err(|_| Error::message("error.stream_event"))?;
    Ok(match raw.kind.as_str() {
        "session_started" => AsrRealtimeEvent::SessionStarted,
        "configured" => AsrRealtimeEvent::Configured,
        "speech_start" => AsrRealtimeEvent::SpeechStart,
        "user_turn_taken" => AsrRealtimeEvent::UserTurnTaken,
        "draft" => AsrRealtimeEvent::Draft {
            text: clean_asr_text(&raw.text),
        },
        "eager_end_of_turn" => AsrRealtimeEvent::EagerEndOfTurn {
            text: clean_asr_text(&raw.text),
        },
        "turn_resumed" => AsrRealtimeEvent::TurnResumed,
        "committed" => {
            let is_user = raw.user_turn
                && raw
                    .turn_kind
                    .as_deref()
                    .is_none_or(|kind| kind == "user");
            AsrRealtimeEvent::Committed {
                text: clean_asr_text(&raw.text),
                user_turn: is_user,
            }
        }
        "session_done" => AsrRealtimeEvent::SessionDone,
        "error" => AsrRealtimeEvent::Error {
            message: if raw.message.is_empty() {
                raw.error
            } else {
                raw.message
            },
            recoverable: raw.recoverable,
        },
        _ => AsrRealtimeEvent::Other,
    })
}

pub async fn connect_asr_realtime(key: &str, manual_ptt: bool) -> Result<FishWsStream> {
    let req = ws_request(FISH_ASR_WS_URL, key, FISH_ASR_REALTIME_MODEL)?;
    let (mut ws, _) = tokio::time::timeout(Duration::from_secs(12), connect_async(req))
        .await
        .map_err(|_| Error::message("error.network_timeout"))?
        .map_err(map_ws_error)?;
    let cfg = encode_asr_config(manual_ptt)?;
    ws.send(WsMessage::Binary(cfg.into()))
        .await
        .map_err(|_| Error::message("error.network_connect"))?;
    Ok(ws)
}
