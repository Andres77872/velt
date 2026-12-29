mod asr_ws;
pub mod duplex;
mod rest;
#[cfg(test)]
mod tests;
mod tts_ws;

pub use asr_ws::{
    AsrRealtimeEvent, connect_asr_realtime, decode_asr_server_frame, encode_asr_agent_speaking,
    encode_asr_audio, encode_asr_config, encode_asr_control,
};
pub use rest::{list_voices, test_key, transcribe_wav, tts_rest_stream};
pub use tts_ws::{
    TtsLiveFrame, TtsPreconnect, connect_tts_live, decode_tts_server_frame, encode_tts_control,
    encode_tts_start, encode_tts_text,
};

use crate::{
    Error, Result,
    audio::{AudioSettings, FishTtsModel, PLAYBACK_SAMPLE_RATE},
};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{client::IntoClientRequest, http::HeaderValue},
};
use zeroize::Zeroizing;

pub const FISH_API_BASE: &str = "https://api.fish.audio";
pub const FISH_APIKEY_SELF_URL: &str = "https://api.fish.audio/apikey/self";
pub const FISH_TTS_REST_URL: &str = "https://api.fish.audio/v1/tts";
pub const FISH_ASR_REST_URL: &str = "https://api.fish.audio/v1/asr";
pub const FISH_MODELS_URL: &str = "https://api.fish.audio/model";
pub const FISH_TTS_WS_URL: &str = "wss://api.fish.audio/v1/tts/live";
pub const FISH_ASR_WS_URL: &str = "wss://api.fish.audio/v1/asr/realtime";

pub const FISH_ASR_BATCH_MODEL: &str = "transcribe-2-pro";
pub const FISH_ASR_REALTIME_MODEL: &str = "transcribe-stream-2";
/// Official Fish Audio default voice ("Sarah") pinned whenever `AudioSettings.voice_id` is blank.
/// Omitting `reference_id` leaves Fish Audio's autoregressive TTS models speaker-unconditioned,
/// causing each new TTS session (every voice call turn, preview, or read-aloud) to sample a
/// fresh random speaker.
pub const FISH_DEFAULT_VOICE_ID: &str = "933563129e564b19a115bedd57b7406a";
/// Hands-free (`turn_detection.mode = "auto"`) silence timeout. Fish measures it in *received*
/// audio, so a client must keep streaming trailing audio this long for the fallback to fire.
pub const FISH_ASR_AUTO_SILENCE_TIMEOUT_MS: u32 = 5_000;

pub fn effective_voice_id(voice_id: &str) -> &str {
    let trimmed = voice_id.trim();
    if trimmed.is_empty() {
        FISH_DEFAULT_VOICE_ID
    } else {
        trimmed
    }
}

pub type FishWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Serialize)]
pub(super) struct TtsProsody {
    pub(super) speed: f32,
    pub(super) volume: f32,
}

#[derive(Serialize)]
pub(super) struct TtsRequestPayload<'a> {
    pub(super) text: &'a str,
    pub(super) format: &'static str,
    pub(super) sample_rate: u32,
    pub(super) latency: &'static str,
    pub(super) normalize: bool,
    pub(super) prosody: TtsProsody,
    pub(super) reference_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) repetition_penalty: Option<f32>,
}

pub(super) fn build_tts_payload<'a>(
    settings: &'a AudioSettings,
    text: &'a str,
) -> TtsRequestPayload<'a> {
    let reference_id = effective_voice_id(&settings.voice_id);
    let (temperature, top_p, repetition_penalty) = if settings.tts_model.supports_sampling_tuning() {
        (
            Some(settings.drama_temperature),
            Some(settings.drama_top_p),
            Some(1.2),
        )
    } else {
        (None, None, None)
    };
    TtsRequestPayload {
        text,
        format: "pcm",
        sample_rate: PLAYBACK_SAMPLE_RATE,
        latency: settings.effective_latency().as_str(),
        normalize: true,
        prosody: TtsProsody {
            speed: settings.tts_speed,
            volume: 0.0,
        },
        reference_id,
        temperature,
        top_p,
        repetition_penalty,
    }
}

pub(super) fn ws_request(
    url: &str,
    key: &str,
    model: &str,
) -> Result<tokio_tungstenite::tungstenite::http::Request<()>> {
    let mut req = authorized_ws(url, key)?;
    let model_val =
        HeaderValue::from_str(model).map_err(|_| Error::message("error.network_start"))?;
    req.headers_mut().insert("model", model_val);
    Ok(req)
}

fn authorized_ws(
    url: &str,
    key: &str,
) -> Result<tokio_tungstenite::tungstenite::http::Request<()>> {
    let mut req = url
        .into_client_request()
        .map_err(|_| Error::message("error.network_start"))?;
    let auth = Zeroizing::new(format!("Bearer {key}"));
    let mut auth_val =
        HeaderValue::from_str(&auth).map_err(|_| Error::message("error.key_characters"))?;
    auth_val.set_sensitive(true);
    req.headers_mut().insert("authorization", auth_val);
    Ok(req)
}

pub fn decode_pcm16_bytes(bytes: &[u8], carry: &mut Option<u8>, out: &mut Vec<i16>) {
    let mut slice = bytes;
    if let Some(prev) = carry.take() {
        if let Some((&first, rest)) = slice.split_first() {
            out.push(i16::from_le_bytes([prev, first]));
            slice = rest;
        } else {
            *carry = Some(prev);
            return;
        }
    }
    let pairs = slice.len() / 2;
    out.reserve(pairs);
    for chunk in slice[..pairs * 2].chunks_exact(2) {
        out.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }
    if slice.len() % 2 == 1 {
        *carry = Some(slice[slice.len() - 1]);
    }
}

pub fn is_voice_not_found_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("reference not found") || lower.contains("reference_id doesn't exist")
}

pub(super) fn map_ws_error(err: tokio_tungstenite::tungstenite::Error) -> Error {
    match err {
        tokio_tungstenite::tungstenite::Error::Http(resp) => {
            let code = resp.status().as_u16();
            let key = match code {
                401 | 403 => "error.http_auth",
                402 => "error.http_credits",
                404 => "error.http_not_found",
                429 => "error.http_rate",
                400 | 422 => "error.http_parameters",
                500..=599 => "error.http_service",
                _ => "error.http_rejected",
            };
            Error::message(key).with("status", code)
        }
        _ => Error::message("error.network_connect"),
    }
}

pub fn fish_model_summary_json(model: FishTtsModel) -> Value {
    json!({
        "model": model.header_value(),
        "sampling_tuning": model.supports_sampling_tuning(),
        "low_latency": model.supports_low_latency(),
    })
}
