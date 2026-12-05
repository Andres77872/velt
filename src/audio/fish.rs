use crate::{
    Error, Result,
    audio::{
        AudioSettings, CAPTURE_SAMPLE_RATE, FishTtsModel, FishVoiceSummary, MAX_TTS_INPUT_BYTES,
        PLAYBACK_SAMPLE_RATE, VoiceCatalogPage, filter::clean_asr_text, sanitize_label,
    },
    provider::{read_json, secret_header, send},
};
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, header, multipart};
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{
        Message as WsMessage,
        client::IntoClientRequest,
        http::HeaderValue,
    },
};
use tokio_util::sync::CancellationToken;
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

const MAX_KEY_CHECK_BYTES: usize = 64 * 1024;
const MAX_CATALOG_BYTES: usize = 2 * 1024 * 1024;
const MAX_ASR_JSON_BYTES: usize = 512 * 1024;
const MAX_TTS_STREAM_BYTES: usize = 64 * 1024 * 1024; // ~22 min @ 24kHz PCM16

#[derive(Serialize)]
struct TtsProsody {
    speed: f32,
    volume: f32,
}

#[derive(Serialize)]
struct TtsRequestPayload<'a> {
    text: &'a str,
    format: &'static str,
    sample_rate: u32,
    latency: &'static str,
    normalize: bool,
    prosody: TtsProsody,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repetition_penalty: Option<f32>,
}

fn build_tts_payload<'a>(settings: &'a AudioSettings, text: &'a str) -> TtsRequestPayload<'a> {
    let reference_id = (!settings.voice_id.trim().is_empty()).then_some(settings.voice_id.trim());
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

/// Authenticated API key check (`GET /apikey/self`).
/// Works for both Classic and Scoped Fish Audio keys without requiring extra scopes.
pub async fn test_key(client: &Client, key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::message("error.fish_key_missing"));
    }
    let auth = Zeroizing::new(format!("Bearer {key}"));
    let req = secret_header(
        client
            .get(FISH_APIKEY_SELF_URL)
            .header(header::ACCEPT, "application/json")
            .timeout(Duration::from_secs(12)),
        "authorization",
        &auth,
    )?;
    let body = read_json(send(req).await?, MAX_KEY_CHECK_BYTES).await?;
    if !body.is_object() {
        return Err(Error::message("error.response_json"));
    }
    Ok(())
}

/// Search the Fish Audio voice catalog (`GET /model`).
pub async fn list_voices(
    client: &Client,
    key: &str,
    query: &str,
    language: Option<&str>,
    self_only: bool,
    licensed_only: bool,
    page: u32,
) -> Result<VoiceCatalogPage> {
    let page = page.max(1);
    let mut params: Vec<(&str, String)> = vec![
        ("page_number", page.to_string()),
        ("page_size", "24".to_owned()),
    ];
    let q = query.trim();
    if !q.is_empty() {
        params.push(("title", sanitize_label(q, 128)));
    }
    if let Some(lang) = language.map(str::trim).filter(|s| !s.is_empty()) {
        params.push(("language", lang.to_owned()));
    }
    if self_only {
        params.push(("self", "true".to_owned()));
    } else if licensed_only {
        params.push(("licensed", "true".to_owned()));
    }
    let auth = Zeroizing::new(format!("Bearer {key}"));
    let req = secret_header(
        client
            .get(FISH_MODELS_URL)
            .query(&params)
            .header(header::ACCEPT, "application/json")
            .timeout(Duration::from_secs(15)),
        "authorization",
        &auth,
    )?;
    let body = read_json(send(req).await?, MAX_CATALOG_BYTES).await?;
    Ok(parse_voice_catalog(&body, page))
}

fn parse_voice_catalog(body: &Value, page: u32) -> VoiceCatalogPage {
    let total = body["total"].as_u64().unwrap_or(0);
    let has_more = body["has_more"].as_bool().unwrap_or(false);
    let mut items = Vec::new();
    if let Some(rows) = body["items"].as_array() {
        for row in rows.iter().take(100) {
            let id = row["_id"]
                .as_str()
                .or_else(|| row["id"].as_str())
                .map(str::trim)
                .unwrap_or_default();
            if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
                continue;
            }
            let title = sanitize_label(row["title"].as_str().unwrap_or(id), 128);
            let description = sanitize_label(row["description"].as_str().unwrap_or_default(), 200);
            let languages = row["languages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|lang| sanitize_label(lang, 16))
                .filter(|lang| !lang.is_empty())
                .take(8)
                .collect();
            let licensed = row["licensed"].as_bool().unwrap_or(false);
            items.push(FishVoiceSummary {
                id: id.to_owned(),
                title: if title.is_empty() {
                    id.to_owned()
                } else {
                    title
                },
                description,
                languages,
                licensed,
            });
        }
    }
    VoiceCatalogPage {
        items,
        total,
        page,
        has_more,
    }
}

/// Stream TTS audio (24 kHz mono PCM16) from `POST https://api.fish.audio/v1/tts`.
pub async fn tts_rest_stream(
    client: &Client,
    key: &str,
    settings: &AudioSettings,
    text: &str,
    cancel: &CancellationToken,
    mut on_pcm: impl FnMut(&[i16]) -> bool,
) -> Result<()> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::message("error.audio_empty_text"));
    }
    let bounded = crate::attachments::prefix(text, MAX_TTS_INPUT_BYTES);
    let payload = build_tts_payload(settings, bounded);
    let auth = Zeroizing::new(format!("Bearer {key}"));
    let req = secret_header(
        client
            .post(FISH_TTS_REST_URL)
            .header("model", settings.tts_model.header_value())
            .json(&payload),
        "authorization",
        &auth,
    )?;
    let resp = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        res = send(req) => res?,
    };
    let mut stream = resp.bytes_stream();
    let mut total_bytes = 0usize;
    let mut carry: Option<u8> = None;
    let mut samples = Vec::with_capacity(4096);

    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            item = tokio::time::timeout(Duration::from_secs(30), stream.next()) => {
                match item {
                    Ok(v) => v,
                    Err(_) => return Err(Error::message("error.network_timeout")),
                }
            }
        };
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk.map_err(|_| Error::message("error.stream_interrupted"))?;
        total_bytes = total_bytes.saturating_add(chunk.len());
        if total_bytes > MAX_TTS_STREAM_BYTES {
            return Err(Error::message("error.response_too_large"));
        }
        decode_pcm16_bytes(&chunk, &mut carry, &mut samples);
        if !samples.is_empty() {
            if !on_pcm(&samples) {
                return Ok(());
            }
            samples.clear();
        }
    }
    Ok(())
}

/// Batch Speech-to-Text (`POST https://api.fish.audio/v1/asr`, `model: transcribe-2-pro`).
pub async fn transcribe_wav(
    client: &Client,
    key: &str,
    wav_bytes: Vec<u8>,
    language: Option<&str>,
) -> Result<String> {
    let part = multipart::Part::bytes(wav_bytes)
        .file_name("dictation.wav")
        .mime_str("audio/wav")
        .map_err(|_| Error::message("error.audio_prepare"))?;
    let mut form = multipart::Form::new()
        .part("audio", part)
        .text("ignore_timestamps", "true")
        .text("diarize", "false");
    if let Some(lang) = language.map(str::trim).filter(|s| !s.is_empty()) {
        form = form.text("language", lang.to_owned());
    }
    let auth = Zeroizing::new(format!("Bearer {key}"));
    let req = secret_header(
        client
            .post(FISH_ASR_REST_URL)
            .header("model", FISH_ASR_BATCH_MODEL)
            .timeout(Duration::from_secs(60))
            .multipart(form),
        "authorization",
        &auth,
    )?;
    let body = read_json(send(req).await?, MAX_ASR_JSON_BYTES).await?;
    let raw = body["text"].as_str().unwrap_or_default();
    Ok(clean_asr_text(raw))
}

fn ws_request(url: &str, key: &str, model: &str) -> Result<tokio_tungstenite::tungstenite::http::Request<()>> {
    let mut req = url
        .into_client_request()
        .map_err(|_| Error::message("error.network_start"))?;
    let auth = Zeroizing::new(format!("Bearer {key}"));
    let mut auth_val =
        HeaderValue::from_str(&auth).map_err(|_| Error::message("error.key_characters"))?;
    auth_val.set_sensitive(true);
    let model_val =
        HeaderValue::from_str(model).map_err(|_| Error::message("error.network_start"))?;
    req.headers_mut().insert("authorization", auth_val);
    req.headers_mut().insert("model", model_val);
    Ok(req)
}

pub type FishWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

// --- Fish Audio Live TTS WebSocket (`wss://api.fish.audio/v1/tts/live`) ---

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
                        .message
                        .unwrap_or_else(|| "TTS finish error".to_owned()),
                ))
            } else {
                Ok(TtsLiveFrame::Finished)
            }
        }
        "error" => Ok(TtsLiveFrame::Error(
            parsed.message.unwrap_or_else(|| "TTS error".to_owned()),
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

// --- Fish Audio Realtime ASR WebSocket (`wss://api.fish.audio/v1/asr/realtime`) ---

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
            silence_timeout_ms: if manual_ptt { 60_000 } else { 5_000 },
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
            message: raw.message,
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

fn map_ws_error(err: tokio_tungstenite::tungstenite::Error) -> Error {
    match err {
        tokio_tungstenite::tungstenite::Error::Http(resp) => {
            let code = resp.status().as_u16();
            let key = match code {
                401 | 403 => "error.http_auth",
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::FishLatency;

    #[test]
    fn tts_start_encodes_msgpack_named_map_and_omits_sampling_for_s3_pro() {
        let mut settings = AudioSettings::default();
        settings.tts_model = FishTtsModel::S3Pro;
        settings.tts_latency = FishLatency::Low;
        let bytes = encode_tts_start(&settings).unwrap();
        let decoded: Value = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(decoded["event"], "start");
        assert_eq!(decoded["request"]["format"], "pcm");
        assert_eq!(decoded["request"]["sample_rate"], PLAYBACK_SAMPLE_RATE);
        assert_eq!(decoded["request"]["latency"], "low");
        assert!(decoded["request"].get("temperature").is_none());
        assert!(decoded["request"].get("reference_id").is_none());
    }

    #[test]
    fn drama_3_includes_sampling_and_s3_pro_free_clamps_latency() {
        let mut drama = AudioSettings::default();
        drama.tts_model = FishTtsModel::Drama3;
        drama.drama_temperature = 0.85;
        drama.drama_top_p = 0.75;
        drama.voice_id = "voice_abc".into();
        let bytes = encode_tts_start(&drama).unwrap();
        let decoded: Value = rmp_serde::from_slice(&bytes).unwrap();
        assert!((decoded["request"]["temperature"].as_f64().unwrap() - 0.85).abs() < 1e-4);
        assert_eq!(decoded["request"]["reference_id"], "voice_abc");

        let mut free = AudioSettings::default();
        free.tts_model = FishTtsModel::S3ProFree;
        free.tts_latency = FishLatency::Low;
        let bytes = encode_tts_start(&free).unwrap();
        let decoded: Value = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!(decoded["request"]["latency"], "balanced");
    }

    #[test]
    fn asr_config_and_server_frames_round_trip() {
        let cfg = encode_asr_config(false).unwrap();
        let decoded: Value = rmp_serde::from_slice(&cfg).unwrap();
        assert_eq!(decoded["type"], "config");
        assert_eq!(decoded["audio"]["format"], "pcm_s16le");
        assert_eq!(decoded["audio"]["sample_rate"], 16_000);
        assert_eq!(decoded["audio"]["channels"], 1);
        assert_eq!(decoded["turn_detection"]["mode"], "auto");
        assert_eq!(decoded["turn_detection"]["eager"], true);
        assert_eq!(decoded["turn_detection"]["silence_timeout_ms"], 5_000);
        assert_eq!(decoded["results"]["drafts"], true);
        assert_eq!(decoded["results"]["diarize"], false);

        let manual_cfg = encode_asr_config(true).unwrap();
        let manual_decoded: Value = rmp_serde::from_slice(&manual_cfg).unwrap();
        assert_eq!(manual_decoded["turn_detection"]["mode"], "manual");
        assert_eq!(manual_decoded["turn_detection"]["eager"], false);
        assert_eq!(manual_decoded["turn_detection"]["silence_timeout_ms"], 60_000);

        let configured_bin = rmp_serde::to_vec_named(&json!({"type": "configured"})).unwrap();
        assert!(matches!(
            decode_asr_server_frame(&configured_bin).unwrap(),
            AsrRealtimeEvent::Configured
        ));

        let committed_bin = rmp_serde::to_vec_named(&json!({
            "type": "committed",
            "text": "<|speaker:0|>Hola mundo",
            "user_turn": true,
            "turn_kind": "user"
        }))
        .unwrap();
        match decode_asr_server_frame(&committed_bin).unwrap() {
            AsrRealtimeEvent::Committed { text, user_turn } => {
                assert_eq!(text, "Hola mundo");
                assert!(user_turn);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_key_uses_apikey_self_with_sensitive_bearer_and_accepts_200() {
        use crate::{audio::audio_http_client, provider::mock_http};

        let client = audio_http_client().unwrap();
        mock_http::install_with_status(&[(
            FISH_APIKEY_SELF_URL,
            200,
            r#"{"key_type":"classic","effective_scopes":["tts:write","stt:write"]}"#,
        )]);
        test_key(&client, "  sk-fish-valid  ").await.unwrap();
        let reqs = mock_http::take_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].method(), reqwest::Method::GET);
        assert_eq!(reqs[0].url().as_str(), FISH_APIKEY_SELF_URL);
        let auth = reqs[0].headers().get(header::AUTHORIZATION).unwrap();
        assert!(auth.is_sensitive());
        assert_eq!(auth.to_str().unwrap(), "Bearer sk-fish-valid");
    }

    #[tokio::test]
    async fn test_key_rejects_401_and_403_with_http_auth_error() {
        use crate::{audio::audio_http_client, provider::mock_http};

        let client = audio_http_client().unwrap();
        for status in [401u16, 403u16] {
            mock_http::install_with_status(&[(
                FISH_APIKEY_SELF_URL,
                status,
                r#"{"status":401,"message":"Invalid Token"}"#,
            )]);
            let err = test_key(&client, "invalid-key").await.unwrap_err();
            let _ = mock_http::take_requests();
            assert_eq!(err.0.key, "error.http_auth");
            let msg_json = serde_json::to_value(&err.0).unwrap();
            assert_eq!(msg_json["args"]["status"], status.to_string());
        }
    }

    #[tokio::test]
    async fn test_key_rejects_non_object_json_and_empty_key() {
        use crate::{audio::audio_http_client, provider::mock_http};

        let client = audio_http_client().unwrap();

        mock_http::install_with_status(&[]);
        let empty_err = test_key(&client, "   ").await.unwrap_err();
        assert_eq!(empty_err.0.key, "error.fish_key_missing");
        assert!(mock_http::take_requests().is_empty());

        mock_http::install_with_status(&[(FISH_APIKEY_SELF_URL, 200, r#""not-an-object""#)]);
        let bad_json_err = test_key(&client, "sk-fish-weird").await.unwrap_err();
        let _ = mock_http::take_requests();
        assert_eq!(bad_json_err.0.key, "error.response_json");
    }

    #[test]
    fn decode_pcm16_handles_odd_chunk_boundaries() {
        let mut carry = None;
        let mut out = Vec::new();
        let raw = [0x01u8, 0x02, 0x03];
        decode_pcm16_bytes(&raw, &mut carry, &mut out);
        assert_eq!(out, vec![i16::from_le_bytes([0x01, 0x02])]);
        assert_eq!(carry, Some(0x03));
        out.clear();
        decode_pcm16_bytes(&[0x04], &mut carry, &mut out);
        assert_eq!(out, vec![i16::from_le_bytes([0x03, 0x04])]);
        assert_eq!(carry, None);
    }

    #[test]
    fn parses_and_sanitizes_fish_voice_catalog() {
        let raw = json!({
            "total": 2,
            "has_more": true,
            "items": [
                {"_id": "v1", "title": "  Elena\nPro ", "description": "Warm Spanish", "languages": ["es", "en"], "licensed": true},
                {"_id": "", "title": "Invalid"}
            ]
        });
        let page = parse_voice_catalog(&raw, 1);
        assert_eq!(page.total, 2);
        assert!(page.has_more);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, "v1");
        assert_eq!(page.items[0].title, "ElenaPro");
        assert_eq!(page.items[0].languages, vec!["es", "en"]);
        assert!(page.items[0].licensed);
    }

    #[test]
    fn decode_tts_server_frame_maps_finish_reason_error_to_error() {
        let ok_stop =
            rmp_serde::to_vec_named(&json!({"event": "finish", "reason": "stop"})).unwrap();
        assert!(matches!(
            decode_tts_server_frame(&ok_stop).unwrap(),
            TtsLiveFrame::Finished
        ));

        let ok_bare = rmp_serde::to_vec_named(&json!({"event": "finish"})).unwrap();
        assert!(matches!(
            decode_tts_server_frame(&ok_bare).unwrap(),
            TtsLiveFrame::Finished
        ));

        let err_with_msg = rmp_serde::to_vec_named(&json!({
            "event": "finish",
            "reason": "error",
            "message": "quota exceeded"
        }))
        .unwrap();
        match decode_tts_server_frame(&err_with_msg).unwrap() {
            TtsLiveFrame::Error(msg) => assert_eq!(msg, "quota exceeded"),
            _ => panic!("expected TtsLiveFrame::Error for finish reason=error"),
        }

        let err_no_msg =
            rmp_serde::to_vec_named(&json!({"event": "finish", "reason": "error"})).unwrap();
        assert!(matches!(
            decode_tts_server_frame(&err_no_msg).unwrap(),
            TtsLiveFrame::Error(_)
        ));
    }
}
