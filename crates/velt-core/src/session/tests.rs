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
    app.ask(Ask {
        profile_id: profile_id.to_owned(),
        question: question.to_owned(),
        skill: None,
        references: vec![],
        voice_mode: false,
    })
    .await
    .unwrap();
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
