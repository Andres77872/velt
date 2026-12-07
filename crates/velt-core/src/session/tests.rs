use super::*;
use crate::{
    config::{Profile, SearchProvider, Secret, Vault},
    http::mock_http,
    provider::{Input, Tool},
};
use serde_json::{Value, json};
use std::time::Duration;

struct SessionVault;

impl Vault for SessionVault {
    fn get(&self, _: &str) -> Result<Secret> {
        Err(Error::message("Unexpected vault access"))
    }
    fn put(&self, _: &str, _: &str) -> Result<()> {
        Err(Error::message("Unexpected vault access"))
    }
    fn remove(&self, _: &str) {}
}

#[tokio::test]
async fn openrouter_recovers_empty_synthesis_without_repeating_search() {
    const MODEL_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
    const SEARCH_URL: &str = "https://google.serper.dev/search";
    const TOOL_REPLY: &str = concat!(
        r#"data: {"choices":[{"delta":{"reasoning_details":[{"type":"reasoning.encrypted","data":"fixture-opaque","format":"anthropic-claude-v1","id":"reason-1","index":0}],"tool_calls":[{"index":0,"id":"call_serper_1","type":"function","function":{"name":"search_web","arguments":"{\"query\":\"Rust "}}]}}]}"#,
        "\n\n",
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"release notes\"}"}}]}}]}"#,
        "\n\n",
        r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
        "\n\ndata: [DONE]\n\n",
    );
    const SEARCH_REPLY: &str = r#"{"organic":[{"title":"Rust release notes","link":"https://example.com/releases","snippet":"Official release fixture."}]}"#;
    const EMPTY_REPLY: &str = concat!(
        r#"data: {"choices":[{"delta":{"reasoning":"Consider the available sources."},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"choices":[{"delta":{"content":""},"finish_reason":"stop"}]}"#,
        "\n\ndata: [DONE]\n\n",
    );
    const CITED_REPLY: &str = r#"{"choices":[{"message":{"role":"assistant","content":"Release details [S1]."},"finish_reason":"stop"}]}"#;
    const DIRECT_REPLY: &str = concat!(
        r#"data: {"choices":[{"delta":{"content":"A direct answer."},"finish_reason":"stop"}]}"#,
        "\n\ndata: [DONE]\n\n",
    );
    mock_http::install(&[
        (MODEL_URL, TOOL_REPLY),
        (SEARCH_URL, SEARCH_REPLY),
        (MODEL_URL, EMPTY_REPLY),
        (MODEL_URL, CITED_REPLY),
        (MODEL_URL, DIRECT_REPLY),
        (MODEL_URL, DIRECT_REPLY),
    ]);

    let root = tempfile::tempdir().unwrap();
    let config = Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
    let profile = serde_json::from_value(json!({
        "name":"Fixture", "provider":"open_router", "dialect":"chat_completions",
        "model":"anthropic/claude-sonnet-5.5",
        "capabilities":{"functions":true},
        "tools":{"web_search":true,"search_provider":"serper"}
    }))
    .unwrap();
    let view = config
        .save_profile(
            profile,
            Some(Secret::new("fixture-model-key".into())),
            true,
            false,
        )
        .unwrap();
    config
        .save_search_key(
            SearchProvider::Serper,
            Some(Secret::new("fixture-search-key".into())),
            true,
        )
        .unwrap();
    let profile_id = view.selected_profile;
    let app = Arc::new(
        Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap(),
    );
    let question = "Please look up the latest Rust release and cite the source.";
    let searched = completed_turn(&app, &profile_id, question).await;
    assert_eq!(searched.answer, "Release details [S1].");
    assert_eq!(searched.search_service, Some("Serper.dev"));
    assert_eq!(searched.citations.len(), 1);
    assert_eq!(searched.citations[0].id, "S1");
    assert_eq!(searched.citations[0].url, "https://example.com/releases");

    let direct = completed_turn(&app, &profile_id, "What is an iterator?").await;
    assert_eq!(direct.search_service, Some("Serper.dev"));
    assert_eq!(direct.answer, "A direct answer.");
    assert!(direct.citations.is_empty());

    let mut profile = app.config.profile(&profile_id).unwrap();
    profile.tools.web_search = false;
    app.config
        .save_profile(profile, None, false, false)
        .unwrap();
    let follow_up = completed_turn(&app, &profile_id, "Summarize the earlier source.").await;
    assert_eq!(follow_up.search_service, None);

    let requests = mock_http::take_requests();
    let bodies: Vec<Value> = requests
        .iter()
        .map(|request| {
            serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap()
        })
        .collect();
    assert_eq!(
        bodies[0]["messages"].as_array().unwrap().last().unwrap()["content"],
        question
    );
    assert_eq!(bodies[0]["tool_choice"], "auto");
    assert_eq!(bodies[0]["tools"][0]["function"]["name"], "search_web");
    assert_eq!(
        requests[0].headers()["authorization"],
        "Bearer fixture-model-key"
    );
    assert_eq!(
        requests[0].headers()["http-referer"],
        "https://github.com/Andres77872/velt"
    );
    assert_eq!(requests[0].headers()["x-title"], "Velt");
    assert_eq!(bodies[1], json!({"q":"Rust release notes","num":5}));
    assert_eq!(requests[1].headers()["x-api-key"], "fixture-search-key");
    assert!(!requests[1].headers().contains_key("authorization"));

    assert_eq!(bodies[2]["tools"], bodies[0]["tools"]);
    assert_eq!(bodies[2]["tool_choice"], "none");
    assert_eq!(bodies[2]["stream"], true);
    let messages = bodies[2]["messages"].as_array().unwrap();
    let (result, earlier) = messages.split_last().unwrap();
    let assistant = earlier.last().unwrap();
    assert_eq!(assistant["tool_calls"][0]["id"], "call_serper_1");
    assert_eq!(
        assistant["reasoning_details"],
        json!([{
            "type":"reasoning.encrypted","data":"fixture-opaque","format":"anthropic-claude-v1",
            "id":"reason-1","index":0
        }])
    );
    assert_eq!(result["role"], "tool");
    assert_eq!(result["tool_call_id"], "call_serper_1");
    let evidence: Value = serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
    assert_eq!(evidence[0]["id"], "S1");
    assert_eq!(evidence[0]["url"], "https://example.com/releases");

    let mut expected_retry = bodies[2].clone();
    expected_retry["stream"] = json!(false);
    assert_eq!(bodies[3], expected_retry);
    assert_eq!(bodies[4]["tool_choice"], "auto");
    assert_eq!(bodies[4]["tools"], bodies[0]["tools"]);
    assert_eq!(bodies[4]["stream"], true);
    assert!(bodies[5].get("tools").is_none());
    let history = bodies[5]["messages"].as_array().unwrap();
    assert!(
        history
            .iter()
            .all(|message| message["role"] != "tool" && message.get("tool_calls").is_none())
    );
    assert!(history.iter().any(|message| {
        message["content"]
            .as_str()
            .is_some_and(|content| content.contains("https://example.com/releases"))
    }));
}

async fn completed_turn(app: &Arc<Assistant>, profile_id: &str, question: &str) -> Turn {
    completed_ask(app, ask(profile_id, question)).await
}

fn ask(profile_id: &str, question: &str) -> Ask {
    Ask {
        profile_id: profile_id.to_owned(),
        question: question.to_owned(),
        skill: None,
        references: vec![],
        voice_mode: false,
        spoken_ms: None,
    }
}

async fn completed_ask(app: &Arc<Assistant>, ask: Ask) -> Turn {
    app.ask(ask).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let mut snapshot = app.snapshot();
            if snapshot.active_id.is_none() {
                let turn = snapshot.turns.pop().unwrap();
                assert_eq!(turn.state, "complete", "status: {:?}", turn.status);
                return turn;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("fixture turn completed")
}

#[test]
fn explicit_search_route_takes_priority_and_retry_preserves_the_destination() {
    let root = tempfile::tempdir().unwrap();
    let config = Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
    let mut profile: Profile = serde_json::from_value(serde_json::json!({
        "name":"Fixture", "provider":"open_ai", "dialect":"responses","model":"fixture",
        "capabilities":{"hosted_search":true,"functions":true}
    }))
    .unwrap();
    profile.normalize().unwrap();
    let input = Input {
        question: "Explain this change".into(),
        attachments: vec![],
        skill: None,
        evidence: vec![],
        deferred_text: false,
        retained_excerpt: String::new(),
    };
    let app = Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap();
    let automatic = app
        .plan(profile.clone(), input.clone(), false, false)
        .unwrap();
    assert_eq!(automatic.tools, [Tool::HostedSearch]);
    assert!(automatic.search_provider.is_none());

    profile.tools.search_provider = Some(SearchProvider::Exa);
    app.config
        .save_search_key(
            SearchProvider::Exa,
            Some(Secret::new("fixture-key".into())),
            true,
        )
        .unwrap();
    let view = app
        .config
        .save_profile(profile, None, false, false)
        .unwrap();
    let mut profile = app.config.profile(&view.selected_profile).unwrap();
    let frozen = app.plan(profile.clone(), input, false, false).unwrap();
    assert_eq!(frozen.tools, [Tool::SearchWeb]);
    assert_eq!(frozen.search_provider, Some(SearchProvider::Exa));
    Assistant::start(&mut app.state.lock().unwrap(), frozen, false);
    app.stop();

    profile.tools.search_provider = Some(SearchProvider::Tavily);
    app.config
        .save_profile(profile, None, false, false)
        .unwrap();
    assert_eq!(
        app.prepare_retry(false).err().unwrap().0.key,
        "error.retry_tools"
    );
    let retry = app.prepare_retry(true).unwrap();
    assert!(retry.frozen.tools.is_empty());
    assert!(retry.frozen.search_provider.is_none());
}

#[test]
fn attachment_image_lookup_deduplication_and_deleted_skill_retry() {
    let root = tempfile::tempdir().unwrap();
    let config = Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
    let skills = Skills::new(root.path().join("skills"));
    let markdown = "---\nname: temp-skill\ndescription: Short fixture.\n---\n\nFollow steps.\n";
    skills.save(markdown, None, true).unwrap();
    let profile: Profile = serde_json::from_value(json!({
        "name":"Fixture", "provider":"open_ai", "dialect":"responses", "model":"fixture"
    }))
    .unwrap();
    let view = config
        .save_profile(profile, Some(Secret::new("k".into())), true, false)
        .unwrap();
    let app = Assistant::new(config, skills, |_| {}).unwrap();

    let first = crate::attachments::from_rgba(2, 2, vec![255; 16]).unwrap();
    let second = crate::attachments::from_rgba(2, 2, vec![128; 16]).unwrap();
    let text = crate::attachments::from_text("notes.txt", "hello".into()).unwrap();
    let snap = app.add_attachments(vec![first, second, text]).unwrap();
    assert_eq!(snap.attachments.len(), 3);
    assert_eq!(snap.attachments[0].name, "Screenshot");
    assert_eq!(snap.attachments[1].name, "Screenshot 2");
    assert_eq!(snap.attachments[2].name, "notes.txt");

    let (bytes, mime) = app.attachment_image(&snap.attachments[0].id).unwrap();
    assert_eq!(mime, "image/png");
    assert!(bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]));
    assert!(app.attachment_image(&snap.attachments[2].id).is_err());
    assert!(app.attachment_image("missing-id").is_err());

    // Transactional batch limit: adding 2 more when 3 exist fails without mutating state.
    let extra1 = crate::attachments::from_text("a.txt", "a".into()).unwrap();
    let extra2 = crate::attachments::from_text("b.txt", "b".into()).unwrap();
    assert_eq!(
        app.add_attachments(vec![extra1, extra2])
            .err()
            .unwrap()
            .0
            .key,
        "error.attachment_limit"
    );
    assert_eq!(app.snapshot().attachments.len(), 3);

    // Deleted skill blocks retry cleanly.
    let saved_profile = app.config.profile(&view.selected_profile).unwrap();
    let selected = app.skills.select("temp-skill", &[]).unwrap();
    let input = Input {
        question: "Run skill".into(),
        attachments: vec![],
        skill: Some(Arc::new(selected)),
        evidence: vec![],
        deferred_text: false,
        retained_excerpt: String::new(),
    };
    let frozen = app.plan(saved_profile, input, true, false).unwrap();
    Assistant::start(&mut app.state.lock().unwrap(), frozen, false);
    app.stop();
    app.skills.delete("temp-skill").unwrap();
    assert_eq!(
        app.prepare_retry(true).err().unwrap().0.key,
        "error.retry_skill_deleted"
    );
}

#[tokio::test]
async fn lifecycle_broadcast_handles_fast_burst_without_lag() {
    let root = tempfile::tempdir().unwrap();
    let config = Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
    let app = Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap();
    let mut rx = app.subscribe_lifecycle();

    for i in 0..600usize {
        let _ = app.lifecycle.send(TurnLifecycle::Delta {
            id: "t1".into(),
            text: format!("tok{i} "),
        });
    }
    let _ = app.lifecycle.send(TurnLifecycle::Complete {
        id: "t1".into(),
        answer: "done".into(),
    });

    let mut deltas = 0usize;
    let mut saw_complete = false;
    while let Ok(ev) = rx.try_recv() {
        match ev {
            TurnLifecycle::Delta { .. } => deltas += 1,
            TurnLifecycle::Complete { id, answer } => {
                assert_eq!(id, "t1");
                assert_eq!(answer, "done");
                saw_complete = true;
            }
            _ => {}
        }
    }
    assert_eq!(deltas, 600);
    assert!(saw_complete);
}

#[tokio::test]
async fn openrouter_probe_connection_retries_empty_stream_and_maps_402_credits() {
    const MODEL_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
    const EMPTY_STREAM: &str = concat!(
        r#"data: {"choices":[{"delta":{"reasoning":"thinking"},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"choices":[{"delta":{"content":""},"finish_reason":"stop"}]}"#,
        "\n\ndata: [DONE]\n\n",
    );
    const NON_STREAM_OK: &str =
        r#"{"choices":[{"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}]}"#;

    let root = tempfile::tempdir().unwrap();
    let config = Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
    let app = Arc::new(
        Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap(),
    );
    let draft: Profile = serde_json::from_value(json!({
        "name": "OpenRouter",
        "provider": "open_router",
        "dialect": "chat_completions",
        "model": "deepseek/deepseek-r1-0528"
    }))
    .unwrap();

    mock_http::install(&[(MODEL_URL, EMPTY_STREAM), (MODEL_URL, NON_STREAM_OK)]);
    app.test_connection_draft(
        draft.clone(),
        Some(Secret::new("sk-or-fixture".into())),
        false,
    )
    .await
    .unwrap();
    let reqs = mock_http::take_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].headers()["x-title"], "Velt");
    let first_body: Value =
        serde_json::from_slice(reqs[0].body().unwrap().as_bytes().unwrap()).unwrap();
    let second_body: Value =
        serde_json::from_slice(reqs[1].body().unwrap().as_bytes().unwrap()).unwrap();
    assert_eq!(first_body["stream"], true);
    assert_eq!(second_body["stream"], false);

    mock_http::install_with_status(&[(MODEL_URL, 402, r#"{"error":{"message":"Insufficient credits"}}"#)]);
    let err = app
        .test_connection_draft(draft, Some(Secret::new("sk-or-fixture".into())), false)
        .await
        .unwrap_err();
    let _ = mock_http::take_requests();
    assert_eq!(err.0.key, "error.http_credits");
}

#[test]
fn validate_call_and_read_attachment_enforce_permissions_and_bounds() {
    use super::tools::{read_attachment, validate_call};
    use crate::provider::Call;

    let att = crate::attachments::from_text("log.txt", "l1\nl2\nl3\nl4\n".into()).unwrap();
    let att_id = att.id.clone();
    let input = Input {
        question: "read".into(),
        attachments: vec![Arc::new(att)],
        skill: None,
        evidence: vec![],
        deferred_text: true,
        retained_excerpt: String::new(),
    };

    let make_c1 = || Call {
        id: "1".into(),
        name: "read_attachment".into(),
        args: json!({"attachment_id": att_id, "start_line": 2, "end_line": 3}),
    };
    let make_c2 = || Call {
        id: "2".into(),
        name: "search_web".into(),
        args: json!({"query": "rust"}),
    };
    assert_eq!(
        validate_call(&[Tool::ReadAttachment], &[make_c1(), make_c2()])
            .err()
            .unwrap()
            .0
            .key,
        "error.one_tool_call"
    );
    assert_eq!(
        validate_call(&[Tool::ReadAttachment], &[make_c2()])
            .err()
            .unwrap()
            .0
            .key,
        "error.tool_permission"
    );
    let c1 = make_c1();
    let (tool, validated) = validate_call(&[Tool::ReadAttachment], std::slice::from_ref(&c1)).unwrap();
    assert_eq!(tool, Tool::ReadAttachment);
    assert_eq!(
        read_attachment(&input, validated).unwrap(),
        ("log.txt".to_owned(), "l2\nl3".to_owned())
    );

    let bad_zero = Call {
        id: "3".into(),
        name: "read_attachment".into(),
        args: json!({"attachment_id": input.attachments[0].id, "start_line": 0, "end_line": 1}),
    };
    assert_eq!(
        read_attachment(&input, &bad_zero).unwrap_err().0.key,
        "error.line_limit"
    );
    let bad_span = Call {
        id: "4".into(),
        name: "read_attachment".into(),
        args: json!({"attachment_id": input.attachments[0].id, "start_line": 1, "end_line": 201}),
    };
    assert_eq!(
        read_attachment(&input, &bad_span).unwrap_err().0.key,
        "error.line_limit"
    );
    let bad_id = Call {
        id: "5".into(),
        name: "read_attachment".into(),
        args: json!({"attachment_id": "missing", "start_line": 1, "end_line": 2}),
    };
    assert_eq!(
        read_attachment(&input, &bad_id).unwrap_err().0.key,
        "error.text_unavailable"
    );
}

const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
const SERPER_URL: &str = "https://google.serper.dev/search";
const STREAMED_ANSWER: &str = concat!(
    r#"data: {"choices":[{"delta":{"content":"A direct answer."},"finish_reason":"stop"}]}"#,
    "\n\ndata: [DONE]\n\n",
);

/// An OpenRouter connection with a session-only key, optionally searching through Serper.
fn openrouter_app(
    root: &std::path::Path,
    search: bool,
    notify: impl Fn(Event) + Send + Sync + 'static,
) -> (Arc<Assistant>, String) {
    let config = Config::open(root.join("settings.json"), Box::new(SessionVault)).unwrap();
    let profile = serde_json::from_value(json!({
        "name":"Fixture", "provider":"open_router", "dialect":"chat_completions",
        "model":"anthropic/claude-sonnet-5.5",
        "capabilities":{"functions":true},
        "tools":{"web_search":search,"search_provider":"serper"}
    }))
    .unwrap();
    let view = config
        .save_profile(
            profile,
            Some(Secret::new("fixture-model-key".into())),
            true,
            false,
        )
        .unwrap();
    if search {
        config
            .save_search_key(
                SearchProvider::Serper,
                Some(Secret::new("fixture-search-key".into())),
                true,
            )
            .unwrap();
    }
    let app = Arc::new(Assistant::new(config, Skills::new(root.join("skills")), notify).unwrap());
    (app, view.selected_profile)
}

async fn eventually<T>(mut probe: impl FnMut() -> Option<T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(value) = probe() {
                return value;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("condition reached")
}

fn json_body(request: &reqwest::Request) -> Value {
    serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap()
}

#[tokio::test]
async fn steps_open_and_close_in_order_for_a_searched_turn() {
    const TOOL_REPLY: &str = concat!(
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"search_web","arguments":"{\"query\":\"Rust   release notes\"}"}}]}}]}"#,
        "\n\n",
        r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
        "\n\ndata: [DONE]\n\n",
    );
    const SEARCH_REPLY: &str = r#"{"organic":[{"title":"Rust release notes","link":"https://example.com/releases","snippet":"Official   release\nfixture."}]}"#;
    const ANSWER_REPLY: &str = concat!(
        r#"data: {"choices":[{"delta":{"content":"Release details "},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"choices":[{"delta":{"content":"[S1]."},"finish_reason":"stop"}]}"#,
        "\n\ndata: [DONE]\n\n",
    );
    mock_http::install(&[
        (OPENROUTER_URL, TOOL_REPLY),
        (SERPER_URL, SEARCH_REPLY),
        (OPENROUTER_URL, ANSWER_REPLY),
    ]);
    let seen = Arc::new(Mutex::new(Vec::<Vec<(String, bool)>>::new()));
    let sink = seen.clone();
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), true, move |event| {
        if let Event::Snapshot { snapshot } = event
            && let Some(turn) = snapshot.turns.last()
        {
            let steps = turn.steps.iter();
            sink.lock().unwrap().push(
                steps
                    .map(|step| (step.key.clone(), step.ended_ms.is_none()))
                    .collect(),
            );
        }
    });

    let turn = completed_turn(&app, &profile_id, "Find the latest Rust release.").await;
    assert_eq!(turn.answer, "Release details [S1].");
    assert!(turn.status.is_none());
    let keys: Vec<_> = turn.steps.iter().map(|step| step.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "connecting",
            "waiting",
            "search_external",
            "read_sources",
            "waiting",
            "writing"
        ]
    );
    for step in &turn.steps {
        assert!(step.ended_ms.unwrap() >= step.started_ms);
    }
    for pair in turn.steps.windows(2) {
        assert!(pair[0].ended_ms.unwrap() <= pair[1].started_ms);
    }
    let labels: Vec<Value> = turn
        .steps
        .iter()
        .map(|step| serde_json::to_value(&step.label).unwrap())
        .collect();
    assert_eq!(labels[0], json!({"key":"steps.connected"}));
    assert_eq!(labels[1], json!({"key":"steps.model_responded"}));
    assert_eq!(
        labels[2],
        json!({"key":"steps.searched_with","args":{"provider":"Serper.dev"}})
    );
    assert_eq!(turn.steps[2].detail.as_deref(), Some("Rust release notes"));
    assert_eq!(
        labels[3],
        json!({"key":"steps.read_sources_one","args":{"count":"1"}})
    );
    assert_eq!(labels[5], json!({"key":"steps.wrote"}));

    // Steps reached the UI live, while each was still running. (`connecting` arrives in the
    // snapshot `ask` returns.)
    let seen = seen.lock().unwrap();
    for key in ["waiting", "search_external", "read_sources", "writing"] {
        assert!(
            seen.iter()
                .any(|steps| steps.last() == Some(&(key.to_owned(), true))),
            "no live snapshot with {key} running"
        );
    }
    assert!(seen.last().unwrap().iter().all(|(_, open)| !open));

    let wire = serde_json::to_value(&turn).unwrap();
    assert_eq!(wire["steps"][0]["key"], "connecting");
    assert!(wire["steps"][0]["detail"].is_null());
    assert!(wire["steps"][0]["started_ms"].as_u64().unwrap() > 1_600_000_000_000);
    assert_eq!(wire["follow_ups"], json!([]));
    assert_eq!(wire["voice_mode"], json!(false));
    assert!(wire["spoken_ms"].is_null());
    assert_eq!(wire["citations"][0]["snippet"], "Official release fixture.");
    assert_eq!(mock_http::take_requests().len(), 3);
}

#[tokio::test]
async fn stopped_turn_closes_its_running_step() {
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});
    let profile = app.config.profile(&profile_id).unwrap();
    let frozen = app.plan(profile, input("Explain"), false, false).unwrap();
    Assistant::start(&mut app.state.lock().unwrap(), frozen, false);
    let running = app.snapshot().turns.pop().unwrap();
    assert_eq!(running.steps.len(), 1);
    assert!(running.steps[0].ended_ms.is_none());
    assert_eq!(running.status.unwrap().key, "turn.connecting");
    let stopped = app.stop().turns.pop().unwrap();
    assert_eq!(stopped.state, "stopped");
    assert!(stopped.steps[0].ended_ms.is_some());
}

fn input(question: &str) -> Input {
    Input {
        question: question.into(),
        attachments: vec![],
        skill: None,
        evidence: vec![],
        deferred_text: false,
        retained_excerpt: String::new(),
    }
}

#[test]
fn steps_stay_within_the_cap_and_merge_repeated_searches() {
    let mut turn = Turn {
        id: "t".into(),
        question: "q".into(),
        answer: String::new(),
        citations: vec![],
        attachments: vec![],
        skill: None,
        skill_revision: None,
        command: None,
        state: "running",
        status: None,
        search_service: None,
        steps: vec![],
        follow_ups: vec![],
        voice_mode: false,
        spoken_ms: None,
    };
    turn.open_step("connecting", Message::new("steps.connected"), None);
    turn.open_step("search_web", Message::new("steps.searched"), None);
    turn.open_step("search_web", Message::new("steps.searched"), None);
    assert_eq!(turn.steps.len(), 2, "a running step is not repeated");
    for round in 0..10 {
        turn.open_step("waiting", Message::new("steps.model_responded"), None);
        turn.open_step(
            "search_external",
            Message::new("steps.searched_with").with("provider", "Exa"),
            Some(format!("query {round}")),
        );
        turn.open_step(
            "read_sources",
            Message::new("steps.read_sources_many").with("count", round + 2),
            None,
        );
    }
    turn.open_step("writing", Message::new("steps.wrote"), None);
    assert!(turn.steps.len() <= types::MAX_STEPS);
    assert_eq!(turn.steps[0].key, "connecting");
    // Near the cap, repeated searches update their latest entry instead of adding more.
    let searches: Vec<_> = turn
        .steps
        .iter()
        .filter(|step| step.key == "search_external")
        .collect();
    assert!(searches.len() <= 2);
    assert_eq!(searches.last().unwrap().detail.as_deref(), Some("query 9"));
    let sources: Vec<_> = turn
        .steps
        .iter()
        .filter(|step| step.key == "read_sources")
        .collect();
    assert!(sources.len() <= 2);
    assert_eq!(
        serde_json::to_value(&sources.last().unwrap().label).unwrap(),
        json!({"key":"steps.read_sources_many","args":{"count":"11"}})
    );
    let (last, earlier) = turn.steps.split_last().unwrap();
    assert_eq!(last.key, "writing");
    assert!(last.ended_ms.is_none());
    assert!(earlier.iter().all(|step| step.ended_ms.is_some()));
    for pair in turn.steps.windows(2) {
        assert!(pair[0].started_ms <= pair[1].started_ms);
    }
    turn.close_steps();
    assert!(turn.steps.iter().all(|step| step.ended_ms.is_some()));
}

#[tokio::test]
async fn follow_ups_are_stored_after_completion_when_enabled() {
    const FOLLOW_UP_REPLY: &str = r#"{"choices":[{"message":{"role":"assistant","content":"1. How do iterators differ from loops?\n2. What does collect do?\n3. What is an iterator?\n4. Can I write my own iterator?"},"finish_reason":"stop"}]}"#;
    mock_http::install(&[
        (OPENROUTER_URL, STREAMED_ANSWER),
        (OPENROUTER_URL, FOLLOW_UP_REPLY),
    ]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});
    assert!(app.config.set_follow_ups(true).unwrap().follow_ups);
    let question = "What is an iterator?";
    let turn = completed_turn(&app, &profile_id, question).await;
    assert_eq!(turn.answer, "A direct answer.");
    let follow_ups = eventually(|| {
        let turn = app.snapshot().turns.pop().unwrap();
        (!turn.follow_ups.is_empty()).then_some(turn.follow_ups)
    })
    .await;
    assert_eq!(
        follow_ups,
        [
            "How do iterators differ from loops?",
            "What does collect do?",
            "Can I write my own iterator?"
        ]
    );
    let requests = mock_http::take_requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[1].headers()["authorization"],
        "Bearer fixture-model-key"
    );
    let body = json_body(&requests[1]);
    assert_eq!(body["stream"], false);
    assert!(body.get("tools").is_none());
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "system");
    assert!(
        messages[0]["content"]
            .as_str()
            .unwrap()
            .contains("three short follow-up questions")
    );
    let prompt = messages[1]["content"].as_str().unwrap();
    assert!(prompt.contains(question) && prompt.contains("A direct answer."));

    // Once the turn is gone (New chat), nothing is requested or stored.
    app.new_chat();
    mock_http::install(&[]);
    let profile = app.config.profile(&profile_id).unwrap();
    app.clone()
        .suggest_follow_ups(turn.id, profile, None, question.into(), turn.answer)
        .await;
    assert!(mock_http::take_requests().is_empty());
    assert!(app.snapshot().turns.is_empty());
}

#[tokio::test]
async fn follow_ups_stay_empty_when_disabled_for_spoken_turns_and_on_failure() {
    // A follow-up request that should not happen would take the next turn's reply, and that
    // turn would then fail.
    mock_http::install_with_status(&[
        (OPENROUTER_URL, 200, STREAMED_ANSWER),
        (OPENROUTER_URL, 200, STREAMED_ANSWER),
        (OPENROUTER_URL, 200, STREAMED_ANSWER),
        (OPENROUTER_URL, 200, STREAMED_ANSWER),
        (OPENROUTER_URL, 500, "{}"),
    ]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});
    completed_turn(&app, &profile_id, "First question?").await;
    completed_turn(&app, &profile_id, "Second question?").await;

    app.config.set_follow_ups(true).unwrap();
    let spoken = completed_ask(
        &app,
        Ask {
            voice_mode: true,
            spoken_ms: Some(1800),
            ..ask(&profile_id, "Third question?")
        },
    )
    .await;
    assert!(spoken.voice_mode);
    assert_eq!(spoken.spoken_ms, Some(1800));
    let typed = completed_turn(&app, &profile_id, "Fourth question?").await;
    assert!(!typed.voice_mode);
    assert_eq!(typed.spoken_ms, None);

    // The typed turn's follow-up request fails with HTTP 500 and leaves the list empty.
    eventually(|| (mock_http::pending() == 0).then_some(())).await;
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
    let snapshot = app.snapshot();
    assert_eq!(snapshot.turns.len(), 4);
    assert!(snapshot.turns.iter().all(|turn| turn.follow_ups.is_empty()));
    assert!(snapshot.turns.iter().all(|turn| turn.state == "complete"));
    assert_eq!(mock_http::take_requests().len(), 5);
}

#[tokio::test]
async fn hash_command_executes_one_shot_isolated_without_search_or_followups_and_allows_fast_profile_mid_chat()
 {
    use crate::commands::{CommandWebSearch, ContextMode, SaveCommandInput};

    mock_http::install(&[
        (OPENROUTER_URL, STREAMED_ANSWER),
        (OPENROUTER_URL, STREAMED_ANSWER),
        (OPENROUTER_URL, STREAMED_ANSWER),
    ]);
    let root = tempfile::tempdir().unwrap();
    let (app, main_profile_id) = openrouter_app(root.path(), true, |_| {});
    // Enable follow-ups globally to verify # commands still skip the extra follow-up request.
    app.config.set_follow_ups(true).unwrap();

    // Add a second "Fast" OpenRouter profile and pin it to `#toen`.
    let fast_view = app
        .config
        .save_profile(
            serde_json::from_value(json!({
                "name": "Fast Model",
                "provider": "open_router",
                "dialect": "chat_completions",
                "model": "fixture/fast-mini",
                "capabilities": { "functions": true },
                "tools": { "web_search": true, "search_provider": "serper" }
            }))
            .unwrap(),
            Some(Secret::new("fixture-fast-key".into())),
            true,
            false,
        )
        .unwrap();
    let fast_profile_id = fast_view
        .profiles
        .iter()
        .find(|entry| entry.profile.name == "Fast Model")
        .unwrap()
        .profile
        .id
        .clone();
    let toen = app
        .commands
        .get("toen", crate::locale::Language::English, &app.command_usage)
        .unwrap();
    app.commands
        .save(SaveCommandInput {
            id: Some("toen".to_owned()),
            slug: toen.slug,
            description: toen.description,
            argument_hint: toen.argument_hint,
            icon: Some(toen.icon),
            aliases: toen.aliases,
            prompt: toen.prompt,
            requires_input: true,
            web_search: CommandWebSearch::Off,
            context_mode: ContextMode::Isolated,
            profile_id: Some(fast_profile_id.clone()),
            enabled: true,
        })
        .unwrap();

    // Turn 1: normal chat on main_profile_id (turns off follow-ups temporarily so request queue stays exact)
    app.config.set_follow_ups(false).unwrap();
    let t1 = completed_turn(&app, &main_profile_id, "Explain Rust lifetimes.").await;
    assert!(t1.command.is_none());

    // Turn 2: `#toen epítome` mid-chat with follow-ups re-enabled -> runs on Fast Model,
    // strips tools, skips history, skips follow-ups, and keeps main_profile_id route intact!
    app.config.set_follow_ups(true).unwrap();
    let t2 = completed_turn(&app, &main_profile_id, "#toen epítome").await;
    assert_eq!(t2.question, "epítome");
    let cmd = t2.command.expect("command metadata");
    assert_eq!(cmd.slug, "toen");
    assert!(cmd.isolated);
    assert_eq!(cmd.profile_name.as_deref(), Some("Fast Model"));
    assert!(t2.search_service.is_none());

    // Turn 3: normal follow-up chat continues seamlessly on main_profile_id with Turn 1 history!
    app.config.set_follow_ups(false).unwrap();
    let t3 = completed_turn(&app, &main_profile_id, "Give one more example.").await;
    assert!(t3.command.is_none());

    let requests = mock_http::take_requests();
    assert_eq!(
        requests.len(),
        3,
        "must not fire search or follow-up requests for #toen"
    );

    let cmd_body = json_body(&requests[1]);
    assert_eq!(cmd_body["model"], "fixture/fast-mini");
    assert!(cmd_body.get("tools").is_none(), "web_search must be stripped");
    let cmd_messages = cmd_body["messages"].as_array().unwrap();
    assert_eq!(
        cmd_messages.len(),
        2,
        "isolated command sends only system + current user message (0 prior turns)"
    );
    assert!(
        cmd_messages[0]["content"]
            .as_str()
            .unwrap()
            .contains("Translate the text into natural, idiomatic English.")
    );
    assert_eq!(
        cmd_messages[1]["content"].as_str().unwrap(),
        "<input>\nepítome\n</input>"
    );

    // Turn 3 replays Turn 1 only (never polluted by isolated Turn 2!)
    let t3_body = json_body(&requests[2]);
    let t3_messages = t3_body["messages"].as_array().unwrap();
    let t3_serialized = t3_body.to_string();
    assert!(t3_serialized.contains("Explain Rust lifetimes."));
    assert!(!t3_serialized.contains("epítome"));
    assert_eq!(t3_messages.len(), 4); // system + t1 user + t1 assistant + t3 user

    // Usage counter recorded
    let updated_toen = app
        .commands
        .get("toen", crate::locale::Language::English, &app.command_usage)
        .unwrap();
    assert_eq!(updated_toen.use_count, 1);
}

#[tokio::test]
async fn hash_command_retry_checks_enablement() {
    mock_http::install_with_status(&[(OPENROUTER_URL, 500, "{}")]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});

    app.ask(ask(&profile_id, "#toen epítome")).await.unwrap();
    let failed = eventually(|| {
        let snapshot = app.snapshot();
        (snapshot.active_id.is_none())
            .then(|| snapshot.turns.last().cloned())
            .flatten()
    })
    .await;
    assert_eq!(failed.state, "failed");

    app.commands.toggle("toen", false).unwrap();
    let err = match app.retry(false).await {
        Ok(_) => panic!("retry must fail when command is disabled"),
        Err(err) => err,
    };
    assert_eq!(err.0.key, "error.retry_command_disabled");
}
