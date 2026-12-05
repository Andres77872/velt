use super::{
    FISH_TTS_WS_URL, FishWsStream, TtsRequestPayload, build_tts_payload, map_ws_error, ws_request,
};
use crate::{Error, Result, audio::AudioSettings};
use futures_util::SinkExt;
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message as WsMessage};

#[derive(Serialize)]
struct TtsStartEvent<'a> {
    event: &'static str,
    request: TtsRequestPayload<'a>,
}

#[derive(Serialize)]
struct TtsTextEvent<'a> {
    event: &'static str,
    text: &'a str,
}

#[derive(Serialize)]
struct TtsSimpleEvent {
    event: &'static str,
}

#[derive(Deserialize)]
struct TtsServerEvent {
    event: String,
    #[serde(default)]
    audio: Option<ByteBuf>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

pub fn encode_tts_start(settings: &AudioSettings) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(&TtsStartEvent {
        event: "start",
        request: build_tts_payload(settings, ""),
    })
    .map_err(|_| Error::message("error.audio_prepare"))
}

pub fn encode_tts_text(text: &str) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(&TtsTextEvent {
        event: "text",
        text,
    })
    .map_err(|_| Error::message("error.audio_prepare"))
}

pub fn encode_tts_control(event: &'static str) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(&TtsSimpleEvent { event })
        .map_err(|_| Error::message("error.audio_prepare"))
}

pub enum TtsLiveFrame {
    Audio(Vec<u8>),
    Finished,
    Error(String),
}

pub fn decode_tts_server_frame(bytes: &[u8]) -> Result<TtsLiveFrame> {
    let parsed: TtsServerEvent =
        rmp_serde::from_slice(bytes).map_err(|_| Error::message("error.stream_event"))?;
    match parsed.event.as_str() {
        "audio" => Ok(TtsLiveFrame::Audio(
            parsed.audio.map(ByteBuf::into_vec).unwrap_or_default(),
        )),
        "finish" => {
            if parsed.reason.as_deref() == Some("error") {
                Ok(TtsLiveFrame::Error(
                    parsed
                        .error
                        .or(parsed.message)
                        .unwrap_or_else(|| "TTS finish error".to_owned()),
                ))
            } else {
                Ok(TtsLiveFrame::Finished)
            }
        }
        "error" => Ok(TtsLiveFrame::Error(
            parsed
                .error
                .or(parsed.message)
                .unwrap_or_else(|| "TTS error".to_owned()),
        )),
        _ => Ok(TtsLiveFrame::Audio(Vec::new())),
    }
}

pub async fn connect_tts_live(key: &str, settings: &AudioSettings) -> Result<FishWsStream> {
    let req = ws_request(FISH_TTS_WS_URL, key, settings.tts_model.header_value())?;
    let (mut ws, _) = tokio::time::timeout(Duration::from_secs(12), connect_async(req))
        .await
        .map_err(|_| Error::message("error.network_timeout"))?
        .map_err(map_ws_error)?;
    let start_frame = encode_tts_start(settings)?;
    ws.send(WsMessage::Binary(start_frame.into()))
        .await
        .map_err(|_| Error::message("error.network_connect"))?;
    Ok(ws)
}
