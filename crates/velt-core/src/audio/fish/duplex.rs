//! Live 3 Converse. One authorized socket carries both sides of a call.
//! https://docs.fish.audio/api-reference/endpoint/websocket/duplex-api-converse
use super::{FishWsStream, authorized_ws, map_ws_error};
use crate::{
    Error, Result,
    audio::{CAPTURE_SAMPLE_RATE, PLAYBACK_SAMPLE_RATE},
    locale::Language,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use serde_json::json;
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

const URL: &str = "wss://api.fish.audio/v1/duplex/converse";
/// Public Fish Live 3 preset. Kept independent of the user's TTS/reading voice.
pub const CLARA: &str = "1c8ce946e6c847e6a3b32a88cce2a1e4";
pub const PLAYOUT_MS: u32 = 240;
pub const FRAME_MS: usize = 40;
pub const FRAME_BYTES: usize = CAPTURE_SAMPLE_RATE as usize * FRAME_MS / 1000 * 2;

pub struct Session {
    pub ws: FishWsStream,
    pub output_rate: u32,
    pub max_text_bytes: usize,
    pub max_seconds: u64,
}

#[derive(Deserialize)]
pub struct AudioFormat {
    encoding: String,
    sample_rate: u32,
    output_sample_rate: u32,
}

#[derive(Deserialize)]
pub struct Limits {
    max_session_s: u64,
    max_text_bytes: usize,
}

#[derive(Deserialize)]
pub struct Agent {
    pub reply_id: Option<String>,
    #[serde(default)]
    pub heard_text: String,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
pub enum Event {
    #[serde(rename = "session.started")]
    Ready { audio: AudioFormat, limits: Limits },
    #[serde(rename = "audio")]
    Audio { data: ByteBuf },
    #[serde(rename = "turn.speech_started")]
    SpeechStarted,
    #[serde(rename = "turn.interim")]
    Interim { text: String },
    #[serde(rename = "turn.eager")]
    Eager {
        turn_id: String,
        eager_id: String,
        text: String,
    },
    #[serde(rename = "turn.resumed")]
    Resumed { eager_id: String },
    #[serde(rename = "turn.dropped")]
    Dropped { turn_id: String },
    #[serde(rename = "turn.committed")]
    Committed {
        turn_id: String,
        kind: String,
        text: String,
        approved_eager_id: Option<String>,
        agent: Option<Agent>,
    },
    #[serde(rename = "reply.started")]
    Started { reply_id: String },
    #[serde(rename = "reply.interrupted")]
    Interrupted {
        reply_id: String,
        heard_text: String,
    },
    #[serde(rename = "reply.done")]
    Done {
        reply_id: String,
        status: String,
        heard_text: String,
    },
    #[serde(rename = "error")]
    Error { code: String, recoverable: bool },
    #[serde(other)]
    Other,
}

pub fn decode(bytes: &[u8]) -> Result<Event> {
    rmp_serde::from_slice(bytes).map_err(|_| Error::message("error.duplex_protocol"))
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(value).map_err(|_| Error::message("error.audio_prepare"))
}

fn start(language: Language) -> Result<Vec<u8>> {
    encode(&json!({
        "type": "session.start",
        "language": match language { Language::Spanish => "es", Language::English => "en" },
        "voice": { "reference_id": CLARA },
        "audio": { "encoding": "pcm_s16le", "sample_rate": CAPTURE_SAMPLE_RATE },
        "turns": { "eager": true, "interim": true, "speech_started": true },
        "backchannel": { "strength": 1 },
        "playback": { "delay_ms": PLAYOUT_MS },
    }))
}

pub async fn connect(key: &str, language: Language) -> Result<Session> {
    let request = authorized_ws(URL, key)?;
    let (mut ws, _) = tokio::time::timeout(Duration::from_secs(12), connect_async(request))
        .await
        .map_err(|_| Error::message("error.network_timeout"))?
        .map_err(map_ws_error)?;
    tokio::time::timeout(Duration::from_secs(20), async {
        ws.send(Message::Binary(start(language)?.into()))
            .await
            .map_err(map_ws_error)?;
        loop {
            match ws.next().await {
                Some(Ok(Message::Binary(data))) => match decode(&data)? {
                    Event::Ready { audio, limits } => {
                        if audio.encoding != "pcm_s16le"
                            || audio.sample_rate != CAPTURE_SAMPLE_RATE
                            || !matches!(
                                audio.output_sample_rate,
                                CAPTURE_SAMPLE_RATE | PLAYBACK_SAMPLE_RATE
                            )
                            || limits.max_text_bytes < 4
                            || limits.max_session_s == 0
                        {
                            return Err(Error::message("error.duplex_protocol"));
                        }
                        return Ok(Session {
                            ws,
                            output_rate: audio.output_sample_rate,
                            max_text_bytes: limits.max_text_bytes.min(4096),
                            max_seconds: limits.max_session_s,
                        });
                    }
                    Event::Error { .. } => return Err(Error::message("error.duplex_start")),
                    _ => return Err(Error::message("error.duplex_protocol")),
                },
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                _ => return Err(Error::message("error.duplex_start")),
            }
        }
    })
    .await
    .map_err(|_| Error::message("error.network_timeout"))?
}

pub fn audio(samples: &[u8]) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Packet<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        #[serde(with = "serde_bytes")]
        data: &'a [u8],
    }
    if samples.len() != FRAME_BYTES {
        return Err(Error::message("error.audio_prepare"));
    }
    encode(&Packet {
        kind: "audio",
        data: samples,
    })
}

pub fn cancel(id: &str) -> Result<Vec<u8>> {
    encode(&json!({"type":"reply.cancel","reply_id":id}))
}

pub fn reply(id: &str, text: &str, flush: bool, last: bool) -> Result<Vec<u8>> {
    encode(&json!({"type":"reply.text","reply_id":id,"text":text,"flush":flush,"last":last}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live3_spanish_session_keeps_the_negotiated_rate_and_text_limit() {
        // Fields reported by session.started on the Linux VEL-8 call with
        // Clara. The speaker uses a different sample rate.
        let start: serde_json::Value =
            rmp_serde::from_slice(&start(Language::Spanish).unwrap()).unwrap();
        assert_eq!(start["voice"]["reference_id"], CLARA);
        assert_eq!(start["language"], "es");
        assert_eq!(start["audio"]["sample_rate"], 16000);
        let packet = encode(&json!({
            "type":"session.started",
            "audio":{"encoding":"pcm_s16le", "sample_rate":16000, "output_sample_rate":16000},
            "limits":{"max_session_s":1800, "max_text_bytes":4096, "idle_s":30}
        }))
        .unwrap();
        let Event::Ready { audio, limits } = decode(&packet).unwrap() else {
            panic!()
        };
        assert_eq!(audio.output_sample_rate, 16000);
        assert_eq!(limits.max_text_bytes, 4096);
    }

    #[test]
    fn reply_receipt_exposes_only_heard_speech() {
        // Documented reply.done example in the Fish Converse reference.
        let packet = encode(&json!({
            "type":"reply.done", "reply_id":"r-1-9f3a", "status":"interrupted",
            "heard_text":"Got it, adding a burger meal.",
            "unheard_text":" What drink would you like with that?",
            "basis":"aligned"
        }))
        .unwrap();
        let Event::Done {
            status, heard_text, ..
        } = decode(&packet).unwrap()
        else {
            panic!()
        };
        assert_eq!(status, "interrupted");
        assert_eq!(heard_text, "Got it, adding a burger meal.");
    }
}
