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
