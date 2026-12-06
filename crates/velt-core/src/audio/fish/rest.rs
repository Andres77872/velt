use super::{
    FISH_APIKEY_SELF_URL, FISH_ASR_BATCH_MODEL, FISH_ASR_REST_URL, FISH_MODELS_URL,
    FISH_TTS_REST_URL, build_tts_payload, decode_pcm16_bytes, is_voice_not_found_error,
};
use crate::{
    Error, Result,
    audio::{
        AudioSettings, FishVoiceSummary, MAX_TTS_INPUT_BYTES, VoiceCatalogPage,
        filter::clean_asr_text, sanitize_label,
    },
    http::{read_json, secret_header, send, send_raw, status_error},
    util::prefix,
};
use futures_util::StreamExt;
use reqwest::{Client, header, multipart};
use serde_json::Value;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

const MAX_KEY_CHECK_BYTES: usize = 64 * 1024;
const MAX_CATALOG_BYTES: usize = 2 * 1024 * 1024;
const MAX_ASR_JSON_BYTES: usize = 512 * 1024;
const MAX_TTS_ERROR_BYTES: usize = 8 * 1024;
const MAX_TTS_STREAM_BYTES: usize = 64 * 1024 * 1024; // ~22 min @ 24kHz PCM16
const TTS_HEADER_TIMEOUT: Duration = Duration::from_secs(20);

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

pub(super) fn parse_voice_catalog(body: &Value, page: u32) -> VoiceCatalogPage {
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
    let bounded = prefix(text, MAX_TTS_INPUT_BYTES);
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
        res = tokio::time::timeout(TTS_HEADER_TIMEOUT, send_raw(req)) => match res {
            Ok(inner) => inner?,
            Err(_) => return Err(Error::message("error.network_timeout")),
        },
    };
    if !resp.status().is_success() {
        let fallback_err = status_error(&resp);
        if matches!(resp.status().as_u16(), 400 | 404)
            && let Ok(body) = read_json(resp, MAX_TTS_ERROR_BYTES).await
        {
            let detail = body["message"]
                .as_str()
                .or_else(|| body["error"].as_str())
                .unwrap_or_default();
            if is_voice_not_found_error(detail) {
                return Err(Error::message("error.voice_not_found"));
            }
        }
        return Err(fallback_err);
    }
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
    transcribe_wav_to(client, FISH_ASR_REST_URL, key, wav_bytes, language).await
}

pub(super) async fn transcribe_wav_to(
    client: &Client,
    url: &str,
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
        .text("diarize", "false")
        .text("tag_audio_events", "false");
    if let Some(lang) = language.map(str::trim).filter(|s| !s.is_empty()) {
        form = form.text("language", lang.to_owned());
    }
    let auth = Zeroizing::new(format!("Bearer {key}"));
    let req = secret_header(
        client
            .post(url)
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
