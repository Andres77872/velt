mod common;

use common::TestVault;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_util::sync::CancellationToken;
use velt_core::{
    attachments,
    audio::{
        AudioSettings, CAPTURE_SAMPLE_RATE, FishTtsModel, audio_http_client, filter, fish, wav,
    },
    config::{Config, Profile, Secret},
    locale::Language,
    provider::{self, Input, Tool, ToolChoice},
    session::{Ask, Assistant, Turn, TurnLifecycle},
    skills::Skills,
};

fn openrouter_profile(model: &str, functions: bool, vision: bool) -> Profile {
    let mut profile: Profile = serde_json::from_value(json!({
        "name": "OpenRouter Live",
        "provider": "open_router",
        "dialect": "chat_completions",
        "model": model,
        "capabilities": {
            "functions": functions,
            "vision": vision,
            "vision_functions": vision && functions
        },
        "tools": {
            "web_search": false
        }
    }))
    .unwrap();
    profile.normalize().unwrap();
    profile
}

async fn wait_complete_turn(app: &Arc<Assistant>, timeout_secs: u64) -> Turn {
    tokio::time::timeout(Duration::from_secs(timeout_secs), async {
        loop {
            let mut snap = app.snapshot();
            if snap.active_id.is_none()
                && let Some(turn) = snap.turns.pop()
            {
                assert_eq!(turn.state, "complete", "status: {:?}", turn.status);
                return turn;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("turn completed before timeout")
}

/// Live OpenRouter API key, catalog, connection probe, streaming/non-streaming chat,
/// long text files, tool calling (`search_web`), vision, and reasoning-model evaluation.
/// Reads `OPENROUTER_KEY` from env or workspace `.env.test`.
/// Run explicitly with:
/// `cargo test --locked -p velt-core --test openrouter live_openrouter_key_and_provider_evaluation -- --ignored --nocapture`
#[tokio::test]
#[ignore = "requires live OPENROUTER_KEY env var or .env.test"]
async fn live_openrouter_key_and_provider_evaluation() {
    let key = common::live_test_key(&["OPENROUTER_KEY"])
        .expect("OPENROUTER_KEY must be set in env or .env.test");
    let root = tempfile::tempdir().unwrap();
    let settings_path = root.path().join("settings.json");
    let config = Config::open(settings_path.clone(), Box::new(TestVault::default())).unwrap();
    let app =
        Arc::new(Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap());

    // 1. Model catalog with live key
    let draft_base = openrouter_profile("openai/gpt-4o-mini", true, true);
    let catalog = app
        .list_models(draft_base.clone(), Some(Secret::new(key.clone())), false)
        .await
        .expect("OpenRouter models catalog");
    assert!(!catalog.is_empty(), "expected OpenRouter models catalog");
    eprintln!("[LIVE] OpenRouter /models -> {} models", catalog.len());

    let model = [
        "openai/gpt-4o-mini",
        "google/gemini-2.0-flash-001",
        "openai/gpt-4.1-mini",
    ]
    .into_iter()
    .find(|id| catalog.iter().any(|m| m.id == *id))
    .unwrap_or("openai/gpt-4o-mini");

    // 2. Draft & saved connection tests (valid, invalid key, missing key, invalid model)
    let valid_draft = openrouter_profile(model, true, true);
    app.test_connection_draft(valid_draft.clone(), Some(Secret::new(key.clone())), false)
        .await
        .expect("valid OpenRouter key must pass test_connection_draft");

    let bad_key_err = app
        .test_connection_draft(
            valid_draft.clone(),
            Some(Secret::new("sk-or-v1-invalid-bogus-key-000000".into())),
            false,
        )
        .await
        .expect_err("bogus OpenRouter key must fail");
    assert_eq!(bad_key_err.0.key, "error.http_auth");

    let missing_key_err = app
        .test_connection_draft(valid_draft.clone(), None, true)
        .await
        .expect_err("clear_key must require key");
    assert_eq!(missing_key_err.0.key, "error.key_required");

    let bad_model_err = app
        .test_connection_draft(
            openrouter_profile("nonexistent-vendor/nonexistent-model-xyz", false, false),
            Some(Secret::new(key.clone())),
            false,
        )
        .await
        .expect_err("invalid model ID must fail");
    assert_eq!(bad_model_err.0.key, "error.http_parameters");

    let view = app
        .config
        .save_profile(valid_draft, Some(Secret::new(key.clone())), false, false)
        .unwrap();
    let profile_id = view.selected_profile.clone();
    assert!(
        !std::fs::read_to_string(&settings_path)
            .unwrap()
            .contains(&key)
    );
    app.test_connection(profile_id.clone())
        .await
        .expect("saved OpenRouter connection test failed");

    // 3. Multi-turn streaming chat & replay
    app.ask(Ask {
        profile_id: profile_id.clone(),
        question: "Remember the code word TANGERINE. Reply with just 'Stored.'".into(),
        skill: None,
        references: vec![],
        voice_mode: false,
        spoken_ms: None,
    })
    .await
    .unwrap();
    let _ = wait_complete_turn(&app, 30).await;

    app.ask(Ask {
        profile_id: profile_id.clone(),
        question: "What was the code word? Reply with just the word.".into(),
        skill: None,
        references: vec![],
        voice_mode: false,
        spoken_ms: None,
    })
    .await
    .unwrap();
    let replay = wait_complete_turn(&app, 30).await;
    assert!(
        replay.answer.to_uppercase().contains("TANGERINE"),
        "unexpected replay answer: {:?}",
        replay.answer
    );

    // 4. Non-streaming path (`stream: false`)
    let mut non_stream = app.config.profile(&profile_id).unwrap();
    non_stream.stream = false;
    let client = provider::client().unwrap();
    let msg = Input {
        question: "Reply with exactly PONG.".into(),
        attachments: vec![],
        skill: None,
        evidence: vec![],
    }
    .message(non_stream.dialect);
    let non_stream_reply = provider::infer(
        &client,
        &non_stream,
        Some(&key),
        &[msg],
        &[],
        ToolChoice::None,
        |_| {},
    )
    .await
    .expect("non-streaming OpenRouter infer failed");
    assert!(non_stream_reply.text.to_uppercase().contains("PONG"));

    // 5. A long text file goes whole: what the question asks for is near its end
    app.new_chat();
    let mut log_text = String::new();
    for i in 1..=600 {
        if i == 550 {
            log_text.push_str("LINE 550 SECRET TOKEN: ORION-7742\n");
        } else {
            log_text.push_str(&format!("Line {i:04}: filler log entry status=ok\n"));
        }
    }
    app.add_attachment(attachments::from_text("server.log", log_text).unwrap())
        .unwrap();
    app.ask(Ask {
        profile_id: profile_id.clone(),
        question: "Which secret token does server.log contain? Return the exact token.".into(),
        skill: None,
        references: vec![],
        voice_mode: false,
        spoken_ms: None,
    })
    .await
    .unwrap();
    let file_turn = wait_complete_turn(&app, 45).await;
    assert!(
        file_turn.answer.contains("ORION-7742"),
        "expected the token of line 550, got: {:?}",
        file_turn.answer
    );

    // 6. Client tool calling (`search_web`), with a prepared result instead of a search
    let search_profile = app.config.profile(&profile_id).unwrap();
    let question = Input {
        question: "Search the web and tell me the latest stable version of Zephyr Quill.".into(),
        attachments: vec![],
        skill: None,
        evidence: vec![],
    };
    let mut messages = vec![question.message(search_profile.dialect)];
    let requested = provider::infer(
        &client,
        &search_profile,
        Some(&key),
        &messages,
        &[Tool::SearchWeb],
        ToolChoice::Auto,
        |_| {},
    )
    .await
    .expect("tool request failed");
    assert_eq!(requested.calls.len(), 1, "expected one search_web call");
    assert_eq!(requested.calls[0].name, "search_web");
    messages.extend(requested.items);
    messages.push(provider::tool_result(
        search_profile.dialect,
        &requested.calls[0].id,
        r#"[{"id":"S1","title":"Zephyr Quill releases","url":"https://example.com/releases","excerpt":"The latest stable version is 7.4.2."}]"#,
    ));
    let answered = provider::infer(
        &client,
        &search_profile,
        Some(&key),
        &messages,
        &[Tool::SearchWeb],
        ToolChoice::None,
        |_| {},
    )
    .await
    .expect("answer with the tool result failed");
    assert!(answered.text.contains("7.4.2"), "got: {:?}", answered.text);

    // 7. Vision (`image_url`)
    app.new_chat();
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for _ in 0..(16 * 16) {
        rgba.extend_from_slice(&[255, 0, 0, 255]);
    }
    app.add_attachment(attachments::from_rgba(16, 16, rgba).unwrap())
        .unwrap();
    app.ask(Ask {
        profile_id: profile_id.clone(),
        question: "What single solid color is this image? Reply with one word.".into(),
        skill: None,
        references: vec![],
        voice_mode: false,
        spoken_ms: None,
    })
    .await
    .unwrap();
    let vision_turn = wait_complete_turn(&app, 30).await;
    assert!(
        vision_turn.answer.to_lowercase().contains("red"),
        "expected red, got: {:?}",
        vision_turn.answer
    );

    // 8. Reasoning model streaming check (if available in catalog)
    if let Some(reason_model) = ["deepseek/deepseek-r1-0528", "openai/o4-mini"]
        .into_iter()
        .find(|id| catalog.iter().any(|m| m.id == *id))
    {
        let r_profile = openrouter_profile(reason_model, false, false);
        let msg = Input {
            question: "What is 17 * 23? Answer with just the number.".into(),
            attachments: vec![],
            skill: None,
            evidence: vec![],
        }
        .message(r_profile.dialect);
        let reply = provider::infer(
            &client,
            &r_profile,
            Some(&key),
            &[msg],
            &[],
            ToolChoice::None,
            |_| {},
        )
        .await
        .expect("reasoning model infer failed");
        assert!(reply.text.contains("391"), "got: {:?}", reply.text);
        if let Some(details) = reply.items[0]["reasoning_details"].as_array() {
            // Coalesced reasoning_details should stay compact (not 1 entry per token)
            assert!(
                details.len() <= 8,
                "expected coalesced reasoning_details, got {} entries",
                details.len()
            );
            eprintln!(
                "[LIVE] OpenRouter reasoning [{reason_model}] -> coalesced {} reasoning_details block(s), answer={:?}",
                details.len(),
                reply.text
            );
        }
    }

    eprintln!("[LIVE] OPENROUTER KEY & PROVIDER EVALUATION PASSED!");
}

/// Text-to-tool integration only. The user-provided sign-off is already transcribed.
/// Uses a session-only key. No microphone, ASR or speech synthesis is involved.
#[tokio::test]
#[ignore = "requires live OPENROUTER_KEY env var or .env.test"]
async fn live_openrouter_call_sign_off() {
    let key = common::live_test_key(&["OPENROUTER_KEY"]).expect("OPENROUTER_KEY");
    let dir = tempfile::tempdir().unwrap();
    let config = Config::open(
        dir.path().join("settings.json"),
        Box::new(TestVault::default()),
    )
    .unwrap();
    let profile = config
        .save_profile(
            openrouter_profile("openai/gpt-4o-mini", true, false),
            Some(Secret::new(key)),
            true,
            false,
        )
        .unwrap()
        .selected_profile;
    let app =
        Arc::new(Assistant::new(config, Skills::new(dir.path().join("skills")), |_| {}).unwrap());
    let mut events = app.subscribe_lifecycle();
    for (question, expected) in [
        ("¿Qué significa la frase «cuelga la llamada»?", false),
        ("Gracias, eso es todo.", true),
    ] {
        let turn_id = app
            .ask(Ask {
                profile_id: profile.clone(),
                question: question.to_owned(),
                voice_mode: true,
                spoken_ms: None,
                skill: None,
                references: vec![],
            })
            .await
            .unwrap()
            .active_id
            .unwrap();
        let turn = wait_complete_turn(&app, 45).await;
        assert!(!turn.answer.trim().is_empty());
        assert_eq!(turn.end_call, expected);
        let completed = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let TurnLifecycle::Complete { id, end_call, .. } = events.recv().await.unwrap()
                    && id == turn_id
                {
                    break end_call;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(completed, expected);
    }
}

/// Live end-to-end Voice Call pipeline combining Fish Audio Realtime ASR + OpenRouter `voice_mode`
/// + `StreamSpeechFilter` + Fish Audio Live WS TTS + Batch ASR intelligibility verification.
/// Run explicitly with:
/// `cargo test --locked -p velt-core --test openrouter live_voice_call_fish_and_openrouter_e2e -- --ignored --nocapture`
#[tokio::test]
#[ignore = "requires live FISH_AUDIO_KEY and OPENROUTER_KEY env vars or .env.test"]
async fn live_voice_call_fish_and_openrouter_e2e() {
    let fish_key = common::live_test_key(&["FISH_AUDIO_KEY", "FISH_API_KEY"])
        .expect("FISH_AUDIO_KEY must be set in env or .env.test");
    let or_key = common::live_test_key(&["OPENROUTER_KEY"])
        .expect("OPENROUTER_KEY must be set in env or .env.test");

    let audio_client = audio_http_client().unwrap();
    let root = tempfile::tempdir().unwrap();
    let config = Config::open(
        root.path().join("settings.json"),
        Box::new(TestVault::default()),
    )
    .unwrap();
    let app =
        Arc::new(Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap());
    let view = app
        .config
        .save_profile(
            openrouter_profile("openai/gpt-4o-mini", false, false),
            Some(Secret::new(or_key)),
            true,
            false,
        )
        .unwrap();
    let profile_id = view.selected_profile;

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

    for (label, lang, prompt, tts_model, expressive) in [
        (
            "EN-s3-pro",
            Language::English,
            "Explain in two short sentences why Rust prevents data races.",
            FishTtsModel::S3Pro,
            false,
        ),
        (
            "ES-drama-3",
            Language::Spanish,
            "Explícame en dos frases cortas qué es la fotosíntesis.",
            FishTtsModel::Drama3,
            true,
        ),
    ] {
        app.new_chat();
        let audio_cfg = AudioSettings {
            tts_model,
            expressive_cues: expressive,
            ..AudioSettings::default()
        };
        app.config.save_audio_settings(audio_cfg.clone()).unwrap();

        // 1. Synthesize user prompt -> 16 kHz PCM
        let mut user_24k = Vec::new();
        fish::tts_rest_stream(
            &audio_client,
            &fish_key,
            &AudioSettings::default(),
            prompt,
            &CancellationToken::new(),
            |p| {
                user_24k.extend_from_slice(p);
                true
            },
        )
        .await
        .unwrap();
        let user_16k = downsample_24_to_16(&user_24k);

        // 2. Fish Realtime ASR (auto-EOT)
        let asr_ws = fish::connect_asr_realtime(&fish_key, false).await.unwrap();
        let (mut asr_sink, mut asr_stream) = asr_ws.split();
        let user_bytes: Vec<u8> = user_16k.iter().flat_map(|s| s.to_le_bytes()).collect();
        let sender = tokio::spawn(async move {
            for chunk in user_bytes.chunks(1280) {
                if asr_sink
                    .send(WsMsg::Binary(fish::encode_asr_audio(chunk).unwrap().into()))
                    .await
                    .is_err()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let silence = vec![0u8; 1280];
            for _ in 0..80 {
                if asr_sink
                    .send(WsMsg::Binary(
                        fish::encode_asr_audio(&silence).unwrap().into(),
                    ))
                    .await
                    .is_err()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let _ = asr_sink
                .send(WsMsg::Binary(
                    fish::encode_asr_control("audio_done").unwrap().into(),
                ))
                .await;
        });

        let mut committed = String::new();
        while let Ok(Some(Ok(WsMsg::Binary(bin)))) =
            tokio::time::timeout(Duration::from_secs(12), asr_stream.next()).await
        {
            if let Ok(fish::AsrRealtimeEvent::Committed { text, user_turn }) =
                fish::decode_asr_server_frame(&bin)
                && user_turn
                && !text.is_empty()
            {
                committed = text;
                break;
            }
        }
        sender.abort();
        assert!(!committed.is_empty(), "[{label}] ASR failed to commit");

        // 3. OpenRouter voice_mode -> StreamSpeechFilter -> Fish Live WS TTS
        let mut life_rx = app.subscribe_lifecycle();
        let t_llm = Instant::now();
        let turn_id = app
            .ask(Ask {
                profile_id: profile_id.clone(),
                question: committed.clone(),
                skill: None,
                references: vec![],
                voice_mode: true,
                spoken_ms: None,
            })
            .await
            .unwrap()
            .active_id
            .unwrap();

        let tts_ws = fish::connect_tts_live(&fish_key, &audio_cfg).await.unwrap();
        let (mut tts_sink, mut tts_stream) = tts_ws.split();
        let tts_reader = tokio::spawn(async move {
            let mut carry = None;
            let mut pcm = Vec::new();
            let mut first_audio: Option<Instant> = None;
            while let Ok(Some(Ok(WsMsg::Binary(bin)))) =
                tokio::time::timeout(Duration::from_secs(20), tts_stream.next()).await
            {
                match fish::decode_tts_server_frame(&bin).unwrap() {
                    fish::TtsLiveFrame::Audio(bytes) => {
                        if first_audio.is_none() && !bytes.is_empty() {
                            first_audio = Some(Instant::now());
                        }
                        fish::decode_pcm16_bytes(&bytes, &mut carry, &mut pcm);
                    }
                    fish::TtsLiveFrame::Finished => break,
                    fish::TtsLiveFrame::Error(msg) => panic!("WS TTS error: {msg}"),
                }
            }
            (pcm, first_audio)
        });

        let mut speech_filter = filter::StreamSpeechFilter::new(lang, expressive);
        let answer_text = loop {
            match tokio::time::timeout(Duration::from_secs(30), life_rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                TurnLifecycle::Delta { id, text } if id == turn_id => {
                    for (piece, flush) in speech_filter.push_delta(&text) {
                        tts_sink
                            .send(WsMsg::Binary(fish::encode_tts_text(&piece).unwrap().into()))
                            .await
                            .unwrap();
                        if flush {
                            tts_sink
                                .send(WsMsg::Binary(
                                    fish::encode_tts_control("flush").unwrap().into(),
                                ))
                                .await
                                .unwrap();
                        }
                    }
                }
                TurnLifecycle::Complete { id, answer, .. } if id == turn_id => {
                    for (piece, flush) in speech_filter.finish() {
                        tts_sink
                            .send(WsMsg::Binary(fish::encode_tts_text(&piece).unwrap().into()))
                            .await
                            .unwrap();
                        if flush {
                            tts_sink
                                .send(WsMsg::Binary(
                                    fish::encode_tts_control("flush").unwrap().into(),
                                ))
                                .await
                                .unwrap();
                        }
                    }
                    tts_sink
                        .send(WsMsg::Binary(
                            fish::encode_tts_control("stop").unwrap().into(),
                        ))
                        .await
                        .unwrap();
                    break answer;
                }
                TurnLifecycle::Failed { id, status } if id == turn_id => {
                    panic!("[{label}] LLM failed: {status:?}");
                }
                _ => {}
            }
        };
        let (reply_pcm, first_audio) = tts_reader.await.unwrap();
        assert!(reply_pcm.len() > 24_000, "[{label}] too few TTS samples");
        let reply_wav =
            wav::encode_pcm16_wav(&downsample_24_to_16(&reply_pcm), CAPTURE_SAMPLE_RATE).unwrap();
        let heard = fish::transcribe_wav(&audio_client, &fish_key, reply_wav, None)
            .await
            .unwrap();
        assert!(!heard.trim().is_empty(), "[{label}] empty spoken audio");
        eprintln!(
            "[LIVE] Voice E2E [{label}] -> TTFA={}ms, audio={:.2}s, answer={answer_text:?}, heard={heard:?}",
            first_audio
                .map(|t| t.saturating_duration_since(t_llm).as_millis())
                .unwrap_or(0),
            reply_pcm.len() as f64 / 24_000.0
        );
    }
    eprintln!("[LIVE] VOICE CALL E2E (FISH + OPENROUTER) PASSED!");
}
