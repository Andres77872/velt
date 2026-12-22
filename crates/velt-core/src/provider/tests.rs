use super::{stream::StreamReply, *};
use serde_json::json;
use std::sync::Arc;

fn feed(dialect: Dialect, records: &[Value]) -> Result<Reply> {
    let mut stream = StreamReply::new(dialect);
    for record in records {
        if stream.event(&record.to_string(), &mut |_| {})? {
            break;
        }
    }
    stream.finish()
}

#[test]
fn fragmented_chat_tool_preserves_reasoning_and_matches_call() {
    let reply = feed(Dialect::ChatCompletions, &[
        json!({"choices":[{"delta":{"reasoning_content":"opaque ","tool_calls":[{"index":0,"id":"call-1","function":{"name":"search_web","arguments":"{\"que"}}]}}]}),
        json!({"choices":[{"delta":{"reasoning_content":"reasoning","tool_calls":[{"index":0,"function":{"arguments":"ry\":\"x\"}"}}]}}]}),
        json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
    ]).unwrap();
    assert_eq!(reply.calls[0].args["query"], "x");
    assert_eq!(reply.items[0]["reasoning_content"], "opaque reasoning");
    assert_eq!(
        tool_result(Dialect::ChatCompletions, &reply.calls[0].id, "test")["tool_call_id"],
        "call-1"
    );
}

#[test]
fn responses_retain_opaque_reasoning_and_native_citations() {
    let reply = feed(Dialect::Responses, &[json!({
        "type":"response.completed", "response":{"status":"completed","output":[
            {"type":"reasoning","encrypted_content":"opaque"},
            {"type":"web_search_call","status":"completed"},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"éclair","annotations":[
                {"type":"url_citation","url":"https://example.com/src","title":"A source","end_index":6}
            ]}]}
        ]}
    })]).unwrap();
    assert!(reply.searched);
    assert_eq!(reply.text, "éclair");
    assert_eq!(reply.citations[0].end, Some(6));
    assert_eq!(reply.items[0]["encrypted_content"], "opaque");
}

#[test]
fn messages_keep_exact_blocks_and_mark_hosted_pause() {
    let reply = feed(Dialect::Messages, &[
        json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"some analysis"}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"signed"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"web_search_tool_result","content":[{"type":"web_search_result","encrypted_content":"searchblob"}]}}),
        json!({"type":"content_block_stop","index":1}),
        json!({"type":"message_delta","delta":{"stop_reason":"pause_turn"}}),
        json!({"type":"message_stop"}),
    ]).unwrap();
    assert!(reply.paused && reply.searched);
    assert_eq!(reply.items[0]["content"][0]["signature"], "signed");
    assert_eq!(
        reply.items[0]["content"][1]["content"][0]["encrypted_content"],
        "searchblob"
    );
}

#[test]
fn premature_eof_does_not_commit_chat() {
    let reply = feed(
        Dialect::ChatCompletions,
        &[json!({"choices":[{"delta":{"content":"Partial"}}]})],
    );
    assert!(reply.is_err());
}

#[test]
fn chat_stream_coalesces_openrouter_reasoning_details_by_index_and_type() {
    let reply = feed(
        Dialect::ChatCompletions,
        &[
            json!({"choices":[{"delta":{"content":"","reasoning":"First","reasoning_details":[{"type":"reasoning.text","text":"First","format":"unknown","index":0}]}}]}),
            json!({"choices":[{"delta":{"content":"","reasoning":" step","reasoning_details":[{"type":"reasoning.text","text":" step","format":"anthropic-claude-v1","id":"r0","index":0}]}}]}),
            json!({"choices":[{"delta":{"content":"","reasoning_details":[{"type":"reasoning.text","signature":"sig-123","id":"r0","index":0}]}}]}),
            json!({"choices":[{"delta":{"content":"","reasoning_details":[{"type":"reasoning.encrypted","data":"opaque-blob","format":"anthropic-claude-v1","id":"r1","index":1}]}}]}),
            json!({"choices":[{"delta":{"content":"31"},"finish_reason":"stop"}]}),
        ],
    )
    .unwrap();
    assert_eq!(reply.text, "31");
    let details = reply.items[0]["reasoning_details"].as_array().unwrap();
    assert_eq!(details.len(), 2);
    assert_eq!(details[0]["type"], "reasoning.text");
    assert_eq!(details[0]["text"], "First step");
    assert_eq!(details[0]["signature"], "sig-123");
    assert_eq!(details[0]["format"], "anthropic-claude-v1");
    assert_eq!(details[0]["id"], "r0");
    assert_eq!(details[1]["type"], "reasoning.encrypted");
    assert_eq!(details[1]["data"], "opaque-blob");
}

#[test]
fn chat_stream_rejects_finish_reason_error_and_choice_error() {
    let finish_err = feed(
        Dialect::ChatCompletions,
        &[
            json!({"choices":[{"delta":{"content":"Hi"}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"error"}]}),
        ],
    )
    .err()
    .expect("finish_reason=error must fail");
    assert_eq!(finish_err.0.key, "error.provider_stream");

    let choice_err = feed(
        Dialect::ChatCompletions,
        &[json!({"choices":[{"error":{"code":502,"message":"Upstream failed"}}]})],
    )
    .err()
    .expect("choice error must fail");
    assert_eq!(choice_err.0.key, "error.provider_stream");
}

#[test]
fn a_stream_that_reports_too_much_text_is_told_apart_from_other_errors() {
    const CODE: &str = "context_length_exceeded";
    let failed = |dialect, event: Value| feed(dialect, &[event]).err().unwrap().0.key;
    for (dialect, event) in [
        // OpenAI: the event as documented, and with its error nested.
        (
            Dialect::Responses,
            json!({"type":"error","code":CODE,"message":"Too long","param":"input"}),
        ),
        (
            Dialect::Responses,
            json!({"type":"error","error":{"type":"invalid_request_error","code":CODE}}),
        ),
        (
            Dialect::Responses,
            json!({"type":"response.failed","response":{"error":{"code":CODE}}}),
        ),
        // OpenRouter: a numeric code, with the type apart.
        (
            Dialect::ChatCompletions,
            json!({"error":{"code":400,"message":"Too long","metadata":{"error_type":CODE}},
                "choices":[{"delta":{"content":""},"finish_reason":"error"}]}),
        ),
    ] {
        assert_eq!(
            failed(dialect, event.clone()),
            "error.context_size",
            "{event}"
        );
    }
    assert_eq!(
        failed(
            Dialect::Responses,
            json!({"type":"error","code":"server_error"})
        ),
        "error.provider_stream"
    );
    assert_eq!(
        failed(
            Dialect::Responses,
            json!({"type":"response.failed","response":{"error":{"code":"server_error"}}})
        ),
        "error.model_stopped"
    );
}

#[test]
fn text_files_go_whole_and_apart_in_every_dialect() {
    let long = format!("{}The last line.", "One more line.\n".repeat(6_000));
    let input = Input {
        question: "Compare them".into(),
        attachments: vec![
            Arc::new(crate::attachments::from_text("long.log", long.clone()).unwrap()),
            Arc::new(crate::attachments::from_text("short.md", "# Note".into()).unwrap()),
        ],
        skill: None,
        evidence: vec![],
    };
    let expected = format!(
        "Compare them\n\nText attachment long.log:\n{long}\n[End of long.log]\
         \n\nText attachment short.md:\n# Note\n[End of short.md]"
    );
    for dialect in [
        Dialect::Responses,
        Dialect::Messages,
        Dialect::ChatCompletions,
    ] {
        let message = input.message(dialect);
        let content = &message["content"];
        let text = content.as_str().or(content[0]["text"].as_str()).unwrap();
        assert!(text == expected, "{dialect:?}");
    }
}

fn fixture(provider: &str, dialect: &str) -> Profile {
    serde_json::from_value(json!({
        "name":"Fixture", "provider":provider, "dialect":dialect, "model":"fixture"
    }))
    .unwrap()
}

fn question(bytes: usize) -> Input {
    Input {
        question: "a".repeat(bytes),
        attachments: vec![],
        skill: None,
        evidence: vec![],
    }
}

/// The messages of a request that Anthropic is asked to keep in its cache.
fn marked(body: &Value) -> Vec<usize> {
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        body.to_string().matches("cache_control").count(),
        messages
            .iter()
            .flat_map(|message| message["content"].as_array().unwrap())
            .filter(|block| block["cache_control"] == json!({"type":"ephemeral"}))
            .count()
    );
    (0..messages.len())
        .filter(|&index| messages[index].to_string().contains("cache_control"))
        .collect()
}

#[test]
fn a_long_text_is_marked_for_anthropic_and_sent_again_as_it_was() {
    let profile = fixture("anthropic", "messages");
    let tools = [Tool::SearchWeb];
    let mut first = question(20);
    first.attachments = vec![
        Arc::new(crate::attachments::from_rgba(2, 2, vec![255; 16]).unwrap()),
        Arc::new(
            crate::attachments::from_text("long.log", "One more line.\n".repeat(2_000)).unwrap(),
        ),
    ];
    let messages = [first.message(profile.dialect)];
    let asked = body(&profile, &messages, &tools, ToolChoice::Auto);
    assert_eq!(marked(&asked), [0]);

    // What a search finds joins the question once it is answered, without touching the marked text.
    first.evidence = vec![Evidence {
        source: Citation {
            id: "S1".into(),
            title: "Release notes".into(),
            url: "https://example.com/releases".into(),
            end: None,
            snippet: None,
        },
        excerpt: "Version 2 is out.".into(),
    }];
    let messages = [
        first.message(profile.dialect),
        assistant_text(profile.dialect, "It has 2,000 lines."),
        question(20).message(profile.dialect),
    ];
    let followed = body(&profile, &messages, &tools, ToolChoice::Auto);
    assert_eq!(marked(&followed), [0]);
    for part in ["model", "system", "tools", "tool_choice"] {
        assert_eq!(followed[part], asked[part], "{part}");
    }
    let blocks = followed["messages"][0]["content"].as_array().unwrap();
    let (evidence, sent) = blocks.split_last().unwrap();
    assert!(sent == asked["messages"][0]["content"].as_array().unwrap());
    let evidence = evidence["text"].as_str().unwrap();
    assert!(evidence.contains("https://example.com/releases"));

    // The other formats have it in the same text as always.
    for dialect in [Dialect::ChatCompletions, Dialect::Responses] {
        let message = first.message(dialect);
        let blocks = message["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 2, "{dialect:?}");
        let text = blocks[1]["text"].as_str().unwrap();
        assert!(text.contains("[End of long.log]\n\nWeb evidence for this question:\n[{"));
    }
}

#[test]
fn only_the_last_long_texts_of_the_person_are_marked() {
    const LONG: usize = 16 * 1024;
    let profile = fixture("anthropic", "messages");
    let messages: Vec<_> = [LONG, LONG, LONG - 1, LONG, 20, LONG]
        .iter()
        .flat_map(|&bytes| {
            [
                question(bytes).message(profile.dialect),
                assistant_text(profile.dialect, &"b".repeat(LONG)),
            ]
        })
        .collect();
    let body = body(&profile, &messages, &[], ToolChoice::Auto);
    assert_eq!(marked(&body), [2, 6, 10]);
}

#[test]
fn a_long_text_is_not_marked_where_nothing_would_read_it_again() {
    let mut long = question(64 * 1024);
    // With an image, the text is in a block of its own in every format.
    long.attachments = vec![Arc::new(
        crate::attachments::from_rgba(2, 2, vec![255; 16]).unwrap(),
    )];
    let tools = [Tool::SearchWeb];
    let anthropic = fixture("anthropic", "messages");
    let messages = [long.message(Dialect::Messages)];
    let after_search = body(&anthropic, &messages, &tools, ToolChoice::None);
    assert!(marked(&after_search).is_empty());
    let command = Some("Translate it");
    let own_instructions = body_with_options(
        &anthropic,
        &messages,
        &tools,
        ToolChoice::Auto,
        false,
        false,
        command,
    );
    assert!(marked(&own_instructions).is_empty());

    for (provider, dialect) in [
        ("open_ai", "responses"),
        ("open_router", "chat_completions"),
        ("compatible", "chat_completions"),
        ("compatible", "responses"),
    ] {
        let profile = fixture(provider, dialect);
        let messages = [long.message(profile.dialect)];
        let body = body(&profile, &messages, &tools, ToolChoice::Auto);
        assert!(!body.to_string().contains("cache_control"), "{provider}");
    }
}

#[test]
fn only_the_reasoning_of_claude_is_left_out_of_an_answer() {
    use super::without_bound_reasoning;

    // Anthropic: the search and the text with its sources stay exactly as they came.
    let thinking = json!({"type":"thinking","thinking":"","signature":"signed"});
    let redacted = json!({"type":"redacted_thinking","data":"opaque"});
    let call = json!({"type":"server_tool_use","id":"srvtoolu_1","name":"web_search","input":{"query":"Rust"}});
    let result = json!({"type":"web_search_tool_result","tool_use_id":"srvtoolu_1","content":[
        {"type":"web_search_result","url":"https://example.com","encrypted_content":"searchblob"}
    ]});
    let text =
        json!({"type":"text","text":"Una respuesta.","citations":[{"url":"https://example.com"}]});
    let written = [
        json!({"role":"assistant","content":[thinking, call, result, redacted, text]}),
        // The rest of a paused answer, when it adds nothing to the text.
        json!({"role":"assistant","content":[thinking]}),
    ];
    assert_eq!(
        without_bound_reasoning(&fixture("anthropic", "messages"), &written),
        [json!({"role":"assistant","content":[call, result, text]})]
    );

    // OpenRouter: the reasoning is Claude's if the model or its format says so.
    let bare = json!({"role":"assistant","content":"Una respuesta."});
    let reasoned = |format: Value| {
        let mut answer = bare.clone();
        answer["reasoning_details"] = json!([
            {"type":"reasoning.text","text":"","signature":"signed","format":format,"index":0}
        ]);
        answer
    };
    for (model, format, left_out) in [
        ("anthropic/claude-opus-5.6", Value::Null, true),
        ("openrouter/auto", json!("anthropic-claude-v1"), true),
        ("openrouter/auto", json!("google-gemini-v1"), false),
        ("openai/gpt-5.5", Value::Null, false),
    ] {
        let mut profile = fixture("open_router", "chat_completions");
        profile.model = model.to_owned();
        let answer = reasoned(format);
        let sent = without_bound_reasoning(&profile, std::slice::from_ref(&answer));
        assert_eq!(
            sent,
            [if left_out { bare.clone() } else { answer }],
            "{model}"
        );
        // An answer without reasoning gets nothing added.
        let bare = std::slice::from_ref(&bare);
        assert_eq!(without_bound_reasoning(&profile, bare), bare, "{model}");
    }

    let items = [
        json!({"type":"reasoning","encrypted_content":"opaque"}),
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"Una respuesta."}]}),
    ];
    assert_eq!(
        without_bound_reasoning(&fixture("open_ai", "responses"), &items),
        items
    );
}

#[test]
fn follow_up_body_is_small_tool_free_and_uses_its_own_instructions() {
    for (provider, dialect) in [
        ("open_ai", "responses"),
        ("anthropic", "messages"),
        ("open_router", "chat_completions"),
    ] {
        let mut profile: Profile = serde_json::from_value(json!({
            "name":"Fixture", "provider":provider, "dialect":dialect, "model":"fixture"
        }))
        .unwrap();
        profile.stream = false;
        let answer = "é".repeat(8 * 1024);
        let body = request::follow_up_body(&profile, "¿Qué es Rust?", &answer);
        assert_eq!(body["stream"], false, "{dialect}");
        assert!(body.get("tools").is_none() && body.get("tool_choice").is_none());
        let text = body.to_string();
        assert!(text.contains("¿Qué es Rust?") && text.contains("three short follow-up"));
        assert!(!text.contains("Cite supplied web source IDs"));
        assert!(text.len() < 12 * 1024, "answer is truncated");
        match profile.dialect {
            Dialect::Messages => {
                assert_eq!(body["max_tokens"], 512);
                assert_eq!(body["messages"].as_array().unwrap().len(), 1);
            }
            Dialect::Responses => {
                assert_eq!(body["max_output_tokens"], 2048);
                assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
            }
            Dialect::ChatCompletions => {
                assert!(body.get("max_tokens").is_none());
                assert_eq!(body["messages"][0]["role"], "system");
            }
        }
    }
}

#[tokio::test]
async fn catalog_tells_what_each_provider_states_about_its_models() {
    use crate::http::mock_http;

    type Stated = (String, [Option<bool>; 3]);
    async fn listed(provider: &str, url: &'static str, body: &'static str) -> Vec<Stated> {
        let profile: Profile = serde_json::from_value(json!({
            "name":"Fixture", "provider":provider, "dialect":"chat_completions", "model":"",
            "base_url":"https://gateway.example/v1"
        }))
        .unwrap();
        mock_http::install(&[(url, body)]);
        let models = list_models(&client().unwrap(), &profile, Some("fixture-key"))
            .await
            .unwrap();
        mock_http::take_requests();
        models
            .into_iter()
            .map(|model| {
                let ModelSupport {
                    vision,
                    functions,
                    hosted_search,
                } = model.supports;
                (model.id, [vision, functions, hosted_search])
            })
            .collect()
    }
    let all = [Some(true); 3];
    let unknown = [None; 3];

    // OpenAI lists identifiers only: known families, and nothing assumed about the rest.
    let openai = listed(
        "open_ai",
        "https://api.openai.com/v1/models",
        r#"{"data":[
            {"id":"chat-latest"}, {"id":"gpt-4.1-mini"}, {"id":"gpt-4.1-nano"}, {"id":"gpt-4o-2024-08-06"},
            {"id":"gpt-4o-audio-preview"}, {"id":"gpt-5.4-mini-2026-03-17"}, {"id":"gpt-5.5"},
            {"id":"gpt-6-sol"}, {"id":"gpt-6.2-cyber"}, {"id":"gpt-image-2"}, {"id":"gpt-realtime-2"},
            {"id":"text-embedding-3-large"}
        ]}"#,
    )
    .await;
    let (known, rest): (Vec<_>, Vec<_>) =
        openai.into_iter().partition(|(_, stated)| *stated == all);
    assert_eq!(
        known.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        [
            "chat-latest",
            "gpt-4.1-mini",
            "gpt-4o-2024-08-06",
            "gpt-5.4-mini-2026-03-17",
            "gpt-5.5",
            "gpt-6-sol"
        ]
    );
    assert_eq!(rest.len(), 6);
    assert!(rest.iter().all(|(_, stated)| *stated == unknown));

    let anthropic = listed(
        "anthropic",
        "https://api.anthropic.com/v1/models?limit=1000",
        r#"{"data":[
            {"id":"claude-a","capabilities":{"image_input":{"supported":true},
                "server_tools":{"supported":true,"web_search":{"supported":true}}}},
            {"id":"claude-b","capabilities":{"image_input":{"supported":false},
                "server_tools":{"supported":false,"web_search":{"supported":false}}}},
            {"id":"claude-c","capabilities":null}
        ]}"#,
    )
    .await;
    assert_eq!(
        anthropic,
        [
            ("claude-a".to_owned(), all),
            (
                "claude-b".to_owned(),
                [Some(false), Some(true), Some(false)]
            ),
            ("claude-c".to_owned(), unknown),
        ]
    );

    let openrouter = listed(
        "open_router",
        "https://openrouter.ai/api/v1/models",
        r#"{"data":[
            {"id":"a/vision","architecture":{"input_modalities":["text","image"]},
                "supported_parameters":["temperature","tools"]},
            {"id":"b/text","architecture":{"input_modalities":["text"]},"supported_parameters":[]}
        ]}"#,
    )
    .await;
    assert_eq!(
        openrouter,
        [
            ("a/vision".to_owned(), [Some(true), Some(true), None]),
            ("b/text".to_owned(), [Some(false), Some(false), None]),
        ]
    );

    // A local server says nothing, and nothing reaches the interface.
    let local = listed(
        "compatible",
        "https://gateway.example/v1/models",
        r#"{"object":"list","data":[{"id":"llama","object":"model"}]}"#,
    )
    .await;
    assert_eq!(local, [("llama".to_owned(), unknown)]);
    let model = CatalogModel {
        id: "llama".into(),
        name: "llama".into(),
        supports: ModelSupport {
            vision: Some(false),
            ..ModelSupport::default()
        },
    };
    assert_eq!(
        serde_json::to_value(model).unwrap(),
        json!({"id":"llama","name":"llama","vision":false})
    );
}
