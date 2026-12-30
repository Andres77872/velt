use super::{rest::parse_voice_catalog, *};
use crate::{
    audio::{FishLatency, audio_http_client},
    http::mock_http,
};
use reqwest::header;

#[test]
fn tts_start_encodes_msgpack_named_map_pins_default_voice_and_omits_sampling_for_s3_pro() {
    let settings = AudioSettings {
        tts_model: FishTtsModel::S3Pro,
        tts_latency: FishLatency::Low,
        voice_id: "   ".into(),
        ..AudioSettings::default()
    };
    let bytes = encode_tts_start(&settings).unwrap();
    let decoded: Value = rmp_serde::from_slice(&bytes).unwrap();
    assert_eq!(decoded["event"], "start");
    assert_eq!(decoded["request"]["format"], "pcm");
    assert_eq!(decoded["request"]["sample_rate"], PLAYBACK_SAMPLE_RATE);
    assert_eq!(decoded["request"]["latency"], "low");
    assert!(decoded["request"].get("temperature").is_none());
    assert_eq!(decoded["request"]["reference_id"], FISH_DEFAULT_VOICE_ID);
}

#[test]
fn drama_3_includes_sampling_and_s3_pro_free_clamps_latency() {
    let drama = AudioSettings {
        tts_model: FishTtsModel::Drama3,
        drama_temperature: 0.85,
        drama_top_p: 0.75,
        voice_id: "voice_abc".into(),
        ..AudioSettings::default()
    };
    let bytes = encode_tts_start(&drama).unwrap();
    let decoded: Value = rmp_serde::from_slice(&bytes).unwrap();
    assert!((decoded["request"]["temperature"].as_f64().unwrap() - 0.85).abs() < 1e-4);
    assert_eq!(decoded["request"]["reference_id"], "voice_abc");

    let free = AudioSettings {
        tts_model: FishTtsModel::S3ProFree,
        tts_latency: FishLatency::Low,
        ..AudioSettings::default()
    };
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
    assert_eq!(
        manual_decoded["turn_detection"]["silence_timeout_ms"],
        60_000
    );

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
    let ok_stop = rmp_serde::to_vec_named(&json!({"event": "finish", "reason": "stop"})).unwrap();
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

    let err_event = rmp_serde::to_vec_named(&json!({
        "event": "error",
        "error": "Reference not found"
    }))
    .unwrap();
    match decode_tts_server_frame(&err_event).unwrap() {
        TtsLiveFrame::Error(msg) => assert_eq!(msg, "Reference not found"),
        _ => panic!("expected TtsLiveFrame::Error with Fish `error` field"),
    }
}

#[tokio::test]
async fn tts_rest_stream_pins_default_voice_when_voice_id_is_blank() {
    let client = audio_http_client().unwrap();
    mock_http::install_with_status(&[(FISH_TTS_REST_URL, 200, "\x01\x00\x02\x00")]);
    let settings = AudioSettings::default();
    let cancel = tokio_util::sync::CancellationToken::new();
    let mut got = Vec::new();
    tts_rest_stream(
        &client,
        "sk-fish-test",
        &settings,
        "Hello",
        &cancel,
        |pcm| {
            got.extend_from_slice(pcm);
            true
        },
    )
    .await
    .unwrap();
    assert_eq!(got, vec![1, 2]);
    let reqs = mock_http::take_requests();
    assert_eq!(reqs.len(), 1);
    let body: Value = serde_json::from_slice(reqs[0].body().unwrap().as_bytes().unwrap()).unwrap();
    assert_eq!(body["reference_id"], FISH_DEFAULT_VOICE_ID);
}

#[tokio::test]
async fn tts_rest_stream_maps_reference_not_found_and_402_credits_and_rejects_empty() {
    let client = audio_http_client().unwrap();
    let settings = AudioSettings {
        voice_id: "missing_voice_123".into(),
        ..AudioSettings::default()
    };
    let cancel = tokio_util::sync::CancellationToken::new();

    // Empty text fails before any HTTP request
    mock_http::install_with_status(&[]);
    let empty_err = tts_rest_stream(&client, "sk-fish-test", &settings, "   ", &cancel, |_| true)
        .await
        .unwrap_err();
    assert_eq!(empty_err.0.key, "error.audio_empty_text");
    assert!(mock_http::take_requests().is_empty());

    // Fish HTTP 400 Reference not found -> error.voice_not_found
    mock_http::install_with_status(&[(
        FISH_TTS_REST_URL,
        400,
        r#"{"message":"Reference not found","status":400}"#,
    )]);
    let err = tts_rest_stream(&client, "sk-fish-test", &settings, "Hello", &cancel, |_| {
        true
    })
    .await
    .unwrap_err();
    let _ = mock_http::take_requests();
    assert_eq!(err.0.key, "error.voice_not_found");

    // Other HTTP 400 -> error.http_parameters
    mock_http::install_with_status(&[(
        FISH_TTS_REST_URL,
        400,
        r#"{"message":"Invalid latency","status":400}"#,
    )]);
    let err = tts_rest_stream(&client, "sk-fish-test", &settings, "Hello", &cancel, |_| {
        true
    })
    .await
    .unwrap_err();
    let _ = mock_http::take_requests();
    assert_eq!(err.0.key, "error.http_parameters");

    // HTTP 402 -> error.http_credits
    mock_http::install_with_status(&[(
        FISH_TTS_REST_URL,
        402,
        r#"{"message":"Insufficient credits"}"#,
    )]);
    let err = tts_rest_stream(&client, "sk-fish-test", &settings, "Hello", &cancel, |_| {
        true
    })
    .await
    .unwrap_err();
    let _ = mock_http::take_requests();
    assert_eq!(err.0.key, "error.http_credits");
}

#[tokio::test]
async fn list_voices_sends_sensitive_bearer_and_expected_query_params() {
    let client = audio_http_client().unwrap();
    let expected_url = "https://api.fish.audio/model?page_number=2&page_size=24&title=Sarah&language=es&licensed=true";
    mock_http::install_with_status(&[(
        expected_url,
        200,
        r#"{"total":1,"has_more":false,"items":[{"_id":"v1","title":"Sarah","languages":["es"],"licensed":true}]}"#,
    )]);
    let page = list_voices(
        &client,
        "sk-fish-key",
        " Sarah ",
        Some("es"),
        false,
        true,
        2,
    )
    .await
    .unwrap();
    assert_eq!(page.page, 2);
    assert_eq!(page.items.len(), 1);
    let reqs = mock_http::take_requests();
    assert_eq!(reqs.len(), 1);
    assert!(
        reqs[0]
            .headers()
            .get(header::AUTHORIZATION)
            .unwrap()
            .is_sensitive()
    );

    let self_url = "https://api.fish.audio/model?page_number=1&page_size=24&self=true";
    mock_http::install_with_status(&[(
        self_url,
        200,
        r#"{"total":0,"has_more":false,"items":[]}"#,
    )]);
    let mine = list_voices(&client, "sk-fish-key", "", None, true, true, 0)
        .await
        .unwrap();
    assert_eq!(mine.page, 1);
    assert!(mine.items.is_empty());
    let _ = mock_http::take_requests();
}

#[tokio::test]
async fn transcribe_wav_sends_model_header_and_disables_diarize_and_audio_event_tags() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        let mut content_len: Option<usize> = None;
        let mut header_end: Option<usize> = None;
        loop {
            let n = socket.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
            if header_end.is_none()
                && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
            {
                header_end = Some(pos + 4);
                let hdrs = String::from_utf8_lossy(&raw[..pos]);
                for line in hdrs.lines() {
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().ok();
                    }
                }
            }
            if let (Some(end), Some(len)) = (header_end, content_len)
                && raw.len() >= end + len
            {
                break;
            }
        }
        let body = r#"{"text":"<|speaker:0|>Hola mundo"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        String::from_utf8_lossy(&raw).into_owned()
    });

    let client = audio_http_client().unwrap();
    let url = format!("http://{addr}/v1/asr");
    let wav = crate::audio::wav::encode_pcm16_wav(&[0, 120, -120, 0], 16_000).unwrap();
    let text = rest::transcribe_wav_to(&client, &url, "sk-fish-test", wav, Some("es"))
        .await
        .unwrap();
    assert_eq!(text, "Hola mundo");

    let captured = server.await.unwrap();
    let lower = captured.to_ascii_lowercase();
    assert!(lower.contains("authorization: bearer sk-fish-test"));
    assert!(lower.contains("model: transcribe-2-pro"));
    assert!(captured.contains("name=\"ignore_timestamps\"\r\n\r\ntrue"));
    assert!(captured.contains("name=\"diarize\"\r\n\r\nfalse"));
    assert!(captured.contains("name=\"tag_audio_events\"\r\n\r\nfalse"));
    assert!(captured.contains("name=\"language\"\r\n\r\nes"));
}

#[test]
fn decode_asr_server_frame_reads_error_fallback_field() {
    let err_bin = rmp_serde::to_vec_named(&json!({
        "type": "error",
        "error": "audio format invalid",
        "recoverable": false
    }))
    .unwrap();
    match decode_asr_server_frame(&err_bin).unwrap() {
        AsrRealtimeEvent::Error {
            message,
            recoverable,
        } => {
            assert_eq!(message, "audio format invalid");
            assert!(!recoverable);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}
