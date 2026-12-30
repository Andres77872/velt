mod common;

use common::TestVault as MemoryVault;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use velt_core::{
    audio::{
        AudioSettings, CAPTURE_SAMPLE_RATE, CallEngine, DictationMode, DictationShortcut,
        FishLatency, FishTtsModel, VoiceInputMode, audio_http_client, filter, fish, wav,
    },
    config::{Config, Profile, Secret},
    locale::Language,
    provider::{self, ToolChoice},
    session::{Ask, Assistant, TurnLifecycle},
    skills::Skills,
};

#[test]
fn live3_is_opt_in_and_keeps_the_reading_voice_and_legacy_audio_schema() {
    // Both desktop clients open v1 settings. The v1 reader rejects new
    // nested audio fields, but ignores optional top-level settings.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let open = || Config::open(path.clone(), Box::new(MemoryVault::default())).unwrap();
    let config = open();
    let mut audio = config.view().audio;
    assert_eq!(audio.call_engine, CallEngine::Cascade);
    audio.call_engine = CallEngine::Live3;
    audio.voice_id = "voice_123".into();
    audio.tts_model = FishTtsModel::Drama3;
    let saved = config.save_audio_settings(audio).unwrap();
    assert_eq!(
        serde_json::to_value(&saved.audio).unwrap()["call_engine"],
        "live3"
    );
    let disk: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(disk["audio"].get("call_engine").is_none());
    let reopened = open();
    let mut active = reopened.audio_settings();
    assert_eq!(active.call_engine, CallEngine::Live3);
    active.call_engine = CallEngine::Cascade;
    reopened.save_audio_settings(active).unwrap();
    let restored = open().view().audio;
    assert_eq!(restored.call_engine, CallEngine::Cascade);
    assert_eq!(restored.voice_id, "voice_123");
    assert_eq!(restored.tts_model, FishTtsModel::Drama3);
}

#[test]
fn audio_settings_and_fish_key_persist_without_exposing_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let config = Config::open(path.clone(), Box::new(MemoryVault::default())).unwrap();

    // Default state
    let view = config.view();
    assert_eq!(view.fish_audio_key_state, "missing");
    assert_eq!(view.audio.tts_model, FishTtsModel::S3Pro);
    assert_eq!(view.audio.voice_input_mode, VoiceInputMode::HandsFree);

    // Save session-only key
    let view = config
        .save_fish_audio_key(Some(Secret::new("sk-fish-test-secret".into())), true)
        .unwrap();
    assert_eq!(view.fish_audio_key_state, "session");
    let raw_disk = std::fs::read_to_string(&path).unwrap();
    assert!(!raw_disk.contains("sk-fish-test-secret"));
    assert_eq!(
        config.fish_audio_key().unwrap().as_str(),
        "sk-fish-test-secret"
    );

    // Save persistent key + drama-3 settings
    let view = config
        .save_fish_audio_key(Some(Secret::new("sk-fish-vault-secret".into())), false)
        .unwrap();
    assert_eq!(view.fish_audio_key_state, "saved");
    let view_json = serde_json::to_string(&view).unwrap();
    assert!(!view_json.contains("sk-fish-vault-secret"));

    let mut next_audio = view.audio;
    next_audio.tts_model = FishTtsModel::Drama3;
    next_audio.tts_latency = FishLatency::Low;
    next_audio.voice_id = "voice_123".into();
    next_audio.voice_name = "Narrator".into();
    next_audio.tts_speed = 1.15;
    next_audio.expressive_cues = true;
    next_audio.dictation_mode = DictationMode::PushToTalk;
    next_audio.dictation_shortcut = DictationShortcut::RightCtrl;
    next_audio.dictation_silence_ms = 1200;
    next_audio.dictation_sounds = false;
    let updated = config.save_audio_settings(next_audio).unwrap();
    assert_eq!(updated.audio.tts_model, FishTtsModel::Drama3);
    assert_eq!(updated.audio.voice_id, "voice_123");
    assert!((updated.audio.tts_speed - 1.15).abs() < 1e-4);
    assert_eq!(updated.audio.dictation_mode, DictationMode::PushToTalk);
    assert_eq!(
        updated.audio.dictation_shortcut,
        DictationShortcut::RightCtrl
    );
    assert_eq!(updated.audio.dictation_silence_ms, 1200);
    assert!(!updated.audio.dictation_sounds);

    // Reload from disk to confirm persistence
    let reopened = Config::open(path.clone(), Box::new(MemoryVault::default())).unwrap();
    let reloaded = reopened.view();
    assert_eq!(reloaded.audio.dictation_mode, DictationMode::PushToTalk);
    assert_eq!(
        reloaded.audio.dictation_shortcut,
        DictationShortcut::RightCtrl
    );
    assert_eq!(reloaded.audio.dictation_silence_ms, 1200);
    assert!(!reloaded.audio.dictation_sounds);

    // Clear key
    let cleared = config.save_fish_audio_key(None, false).unwrap();
    assert_eq!(cleared.fish_audio_key_state, "missing");
    assert_eq!(
        config.fish_audio_key().unwrap_err().0.key,
        "error.fish_key_missing"
    );
}

#[test]
fn voice_call_prompt_applies_across_all_dialects_only_in_voice_mode() {
    for (provider_kind, dialect) in [
        ("open_ai", "responses"),
        ("anthropic", "messages"),
        ("open_router", "chat_completions"),
    ] {
        let profile: Profile = serde_json::from_value(serde_json::json!({
            "id": "p1",
            "name": "Test",
            "provider": provider_kind,
            "dialect": dialect,
            "model": "test-model",
        }))
        .unwrap();
        let plain = provider::body_with_voice(&profile, &[], &[], ToolChoice::None, false, false);
        let voice = provider::body_with_voice(&profile, &[], &[], ToolChoice::None, true, false);
        let expr = provider::body_with_voice(&profile, &[], &[], ToolChoice::None, true, true);

        let plain_s = plain.to_string();
        let voice_s = voice.to_string();
        let expr_s = expr.to_string();
        assert!(!plain_s.contains("Voice call mode is active"));
        assert!(voice_s.contains("Voice call mode is active"));
        assert!(voice_s.contains("same language the user just spoke"));
        assert!(!voice_s.contains("[warmly]"));
        assert!(expr_s.contains("[warmly]"));
    }
}

#[test]
fn assistant_lifecycle_and_turn_answer_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let config = Config::open(
        dir.path().join("settings.json"),
        Box::new(MemoryVault::default()),
    )
    .unwrap();
    let app =
        Arc::new(Assistant::new(config, Skills::new(dir.path().join("skills")), |_| {}).unwrap());
    let _rx = app.subscribe_lifecycle();
    assert_eq!(
        app.turn_answer("missing").unwrap_err().0.key,
        "error.audio_empty_text"
    );
    let ask_json = serde_json::json!({
        "profile_id": "p",
        "question": "hi"
    });
    let ask: Ask = serde_json::from_value(ask_json).unwrap();
    assert!(!ask.voice_mode);
    let _ = std::mem::size_of::<TurnLifecycle>();
}

/// Live end-to-end evaluation against Fish Audio (`s3-pro`, `drama-3`, `s3-pro-free`,
/// `transcribe-2-pro`, `transcribe-stream-2`, and `GET /model`).
/// Reads `FISH_AUDIO_KEY` (or legacy `FISH_API_KEY`) from env or workspace `.env.test`.
/// Run explicitly with:
/// `cargo test --locked -p velt-core --test audio live_fish_audio_evaluation -- --ignored --nocapture`
#[tokio::test]
#[ignore = "requires live FISH_AUDIO_KEY (or FISH_API_KEY) env var or .env.test"]
async fn live_fish_audio_evaluation() {
    let key = common::live_test_key(&["FISH_AUDIO_KEY", "FISH_API_KEY"])
        .expect("FISH_AUDIO_KEY or FISH_API_KEY must be set in env or .env.test");
    let client = audio_http_client().unwrap();

    // 1. Key check (valid passes, bogus fails 401) + Voice catalog (GET /model)
    let bad_err = fish::test_key(&client, "invalid-bogus-key-12345")
        .await
        .expect_err("bogus Fish key must fail verification");
    assert_eq!(bad_err.0.key, "error.http_auth");
    fish::test_key(&client, &key)
        .await
        .expect("test_key failed");
    let catalog = fish::list_voices(&client, &key, "", Some("en"), false, true, 1)
        .await
        .expect("list_voices failed");
    assert!(!catalog.items.is_empty(), "expected licensed EN voices");
    eprintln!(
        "[LIVE] GET /model -> total={}, first={} ({})",
        catalog.total, catalog.items[0].title, catalog.items[0].id
    );

    // 2. REST TTS streaming for s3-pro, drama-3, and s3-pro-free (with TTFA timing)
    let cancel = CancellationToken::new();
    for model in [
        FishTtsModel::S3Pro,
        FishTtsModel::Drama3,
        FishTtsModel::S3ProFree,
    ] {
        let settings = AudioSettings {
            tts_model: model,
            tts_latency: FishLatency::Low, // verifies s3-pro-free clamps safely
            ..AudioSettings::default()
        };
        let mut sample_count = 0usize;
        let t0 = std::time::Instant::now();
        let mut ttfa_ms: Option<u128> = None;
        let spoken = filter::prepare_read_aloud(
            "Hello from Velt [S1]. Everything works smoothly.",
            Language::English,
            false,
        );
        fish::tts_rest_stream(&client, &key, &settings, &spoken, &cancel, |pcm| {
            if ttfa_ms.is_none() && !pcm.is_empty() {
                ttfa_ms = Some(t0.elapsed().as_millis());
            }
            sample_count += pcm.len();
            true
        })
        .await
        .unwrap_or_else(|e| panic!("REST TTS [{model:?}] failed: {e}"));
        assert!(sample_count > 12_000, "too few samples for {model:?}");
        eprintln!(
            "[LIVE] POST /v1/tts [{}] -> TTFA={}ms, total={}ms, {} samples ({:.2}s @ 24kHz)",
            model.header_value(),
            ttfa_ms.unwrap_or(0),
            t0.elapsed().as_millis(),
            sample_count,
            sample_count as f64 / 24_000.0
        );
    }

    // 2b. Invalid voice_id on REST TTS must map cleanly to error.voice_not_found
    let bad_voice_settings = AudioSettings {
        voice_id: "nonexistent_voice_id_12345".into(),
        ..AudioSettings::default()
    };
    let bad_voice_err =
        fish::tts_rest_stream(&client, &key, &bad_voice_settings, "Hello", &cancel, |_| {
            true
        })
        .await
        .expect_err("invalid voice_id must fail");
    assert_eq!(bad_voice_err.0.key, "error.voice_not_found");

    // 3. Live WS TTS (wss://api.fish.audio/v1/tts/live) for s3-pro (ES), drama-3 (EN w/ cue), and s3-pro-free
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message as WsMsg;
    let mut captured_es_24k: Vec<i16> = Vec::new();
    let mut captured_en_24k: Vec<i16> = Vec::new();
    for model in [
        FishTtsModel::S3Pro,
        FishTtsModel::Drama3,
        FishTtsModel::S3ProFree,
    ] {
        let settings = AudioSettings {
            tts_model: model,
            tts_latency: FishLatency::Low, // verifies s3-pro-free clamps safely on WS too
            ..AudioSettings::default()
        };
        let t_conn = std::time::Instant::now();
        let mut ws = fish::connect_tts_live(&key, &settings)
            .await
            .unwrap_or_else(|e| panic!("WS TTS connect [{model:?}] failed: {e}"));
        let conn_ms = t_conn.elapsed().as_millis();
        let text = match model {
            FishTtsModel::S3Pro => "Hola desde Velt, ¿cómo puedo ayudarte hoy? ",
            FishTtsModel::Drama3 => {
                "[warmly] Hello from Drama three! Voice mode is ready for your questions. "
            }
            FishTtsModel::S3ProFree => "Free tier live streaming works cleanly. ",
        };
        let t_send = std::time::Instant::now();
        ws.send(WsMsg::Binary(fish::encode_tts_text(text).unwrap().into()))
            .await
            .unwrap();
        ws.send(WsMsg::Binary(
            fish::encode_tts_control("flush").unwrap().into(),
        ))
        .await
        .unwrap();
        ws.send(WsMsg::Binary(
            fish::encode_tts_control("stop").unwrap().into(),
        ))
        .await
        .unwrap();
        let mut carry = None;
        let mut pcm = Vec::new();
        let mut ttfa_ms: Option<u128> = None;
        while let Some(frame) = ws.next().await {
            if let Ok(WsMsg::Binary(bin)) = frame {
                match fish::decode_tts_server_frame(&bin).unwrap() {
                    fish::TtsLiveFrame::Audio(bytes) => {
                        if ttfa_ms.is_none() && !bytes.is_empty() {
                            ttfa_ms = Some(t_send.elapsed().as_millis());
                        }
                        fish::decode_pcm16_bytes(&bytes, &mut carry, &mut pcm);
                    }
                    fish::TtsLiveFrame::Finished => break,
                    fish::TtsLiveFrame::Error(msg) => panic!("WS TTS error: {msg}"),
                }
            }
        }
        assert!(pcm.len() > 16_000, "too few WS PCM samples for {model:?}");
        eprintln!(
            "[LIVE] WS /v1/tts/live [{}] -> connect={}ms, TTFA={}ms, total={}ms, {} samples ({:.2}s @ 24kHz)",
            model.header_value(),
            conn_ms,
            ttfa_ms.unwrap_or(0),
            t_send.elapsed().as_millis(),
            pcm.len(),
            pcm.len() as f64 / 24_000.0
        );
        if model == FishTtsModel::S3Pro {
            captured_es_24k = pcm;
        } else if model == FishTtsModel::Drama3 {
            captured_en_24k = pcm;
        }
    }

    let downsample_24_to_16 = |src: &[i16]| -> Vec<i16> {
        (0..(src.len() * 2 / 3))
            .map(|i| {
                let pos = i as f32 * 1.5;
                let idx = (pos as usize).min(src.len().saturating_sub(2));
                let frac = pos - idx as f32;
                let a = src[idx] as f32;
                let b = src[idx + 1] as f32;
                (a + (b - a) * frac).round() as i16
            })
            .collect()
    };
    let pcm_es_16k = downsample_24_to_16(&captured_es_24k);
    let pcm_en_16k = downsample_24_to_16(&captured_en_24k);

    // 4. Batch ASR (POST /v1/asr, transcribe-2-pro) — Spanish + English round-trip
    for (label, pcm_16k, expected_word) in
        [("ES", &pcm_es_16k, "hola"), ("EN", &pcm_en_16k, "hello")]
    {
        let t_asr = std::time::Instant::now();
        let wav_bytes = wav::encode_pcm16_wav(pcm_16k, CAPTURE_SAMPLE_RATE).unwrap();
        let transcript = fish::transcribe_wav(&client, &key, wav_bytes, None)
            .await
            .unwrap_or_else(|e| panic!("transcribe_wav [{label}] failed: {e}"));
        eprintln!(
            "[LIVE] POST /v1/asr [transcribe-2-pro {label}] ({}ms) -> {:?}",
            t_asr.elapsed().as_millis(),
            transcript
        );
        assert!(
            transcript.to_lowercase().contains(expected_word),
            "unexpected {label} batch transcript: {transcript}"
        );
    }

    // 4b. Near-silence WAV must return empty text (not "[noise]") thanks to tag_audio_events=false
    let quiet_pcm: Vec<i16> = (0..CAPTURE_SAMPLE_RATE as usize)
        .map(|i| if i % 2 == 0 { 1 } else { -1 })
        .collect();
    let quiet_wav = wav::encode_pcm16_wav(&quiet_pcm, CAPTURE_SAMPLE_RATE).unwrap();
    let quiet_text = fish::transcribe_wav(&client, &key, quiet_wav, None)
        .await
        .expect("transcribe_wav quiet failed");
    assert!(
        quiet_text.trim().is_empty(),
        "expected empty transcript for near-silence, got: {quiet_text:?}"
    );

    // 5. Realtime ASR WS (wss://api.fish.audio/v1/asr/realtime, transcribe-stream-2) — auto EOT (ES) + manual PTT finalize (EN)
    for (label, manual_ptt, pcm_16k) in [
        ("auto-EOT ES", false, &pcm_es_16k),
        ("manual-PTT EN", true, &pcm_en_16k),
    ] {
        let t_ws = std::time::Instant::now();
        let asr_ws = fish::connect_asr_realtime(&key, manual_ptt)
            .await
            .unwrap_or_else(|e| panic!("connect_asr_realtime [{label}] failed: {e}"));
        let (mut sink, mut stream) = asr_ws.split();
        let pcm_bytes: Vec<u8> = pcm_16k.iter().flat_map(|s| s.to_le_bytes()).collect();
        let sender = tokio::spawn(async move {
            for chunk in pcm_bytes.chunks(1280) {
                let frame = fish::encode_asr_audio(chunk).unwrap();
                if sink.send(WsMsg::Binary(frame.into())).await.is_err() {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            if manual_ptt {
                let _ = sink
                    .send(WsMsg::Binary(
                        fish::encode_asr_control("finalize").unwrap().into(),
                    ))
                    .await;
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            } else {
                let silence = vec![0u8; 1280];
                for _ in 0..40 {
                    let frame = fish::encode_asr_audio(&silence).unwrap();
                    if sink.send(WsMsg::Binary(frame.into())).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            }
            let _ = sink
                .send(WsMsg::Binary(
                    fish::encode_asr_control("audio_done").unwrap().into(),
                ))
                .await;
        });

        let mut drafts = 0usize;
        let mut committed = String::new();
        while let Some(frame) = stream.next().await {
            if let Ok(WsMsg::Binary(bin)) = frame {
                match fish::decode_asr_server_frame(&bin).unwrap() {
                    fish::AsrRealtimeEvent::Draft { text } => {
                        drafts += 1;
                        eprintln!("[LIVE] WS ASR [{label}] draft #{drafts}: {text}");
                    }
                    fish::AsrRealtimeEvent::Committed { text, user_turn } => {
                        eprintln!(
                            "[LIVE] WS ASR [{label}] committed (user_turn={user_turn}, {}ms): {text}",
                            t_ws.elapsed().as_millis()
                        );
                        if user_turn && !text.is_empty() {
                            committed = text;
                        }
                    }
                    fish::AsrRealtimeEvent::SessionDone => break,
                    fish::AsrRealtimeEvent::Error {
                        message,
                        recoverable: false,
                    } => {
                        panic!("fatal ASR WS error [{label}]: {message}");
                    }
                    _ => {}
                }
            }
        }
        let _ = sender.await;
        assert!(
            !committed.is_empty(),
            "expected committed transcript from transcribe-stream-2 [{label}]"
        );
    }
    eprintln!(
        "[LIVE] ALL 5 FISH AUDIO ENDPOINTS (EN + ES, AUTO + PTT, S3-PRO + DRAMA-3 + FREE) PASSED!"
    );
}
