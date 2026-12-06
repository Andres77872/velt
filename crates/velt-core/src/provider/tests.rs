use super::{stream::StreamReply, *};
use serde_json::json;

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
        json!({"choices":[{"delta":{"reasoning_content":"opaque ","tool_calls":[{"index":0,"id":"call-1","function":{"name":"read_attachment","arguments":"{\"attachment_"}}]}}]}),
        json!({"choices":[{"delta":{"reasoning_content":"reasoning","tool_calls":[{"index":0,"function":{"arguments":"id\":\"x\",\"start_line\":1,\"end_line\":2}"}}]}}]}),
        json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
    ]).unwrap();
    assert_eq!(reply.calls[0].args["attachment_id"], "x");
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
