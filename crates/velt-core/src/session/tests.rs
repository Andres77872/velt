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
    let app =
        Arc::new(Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap());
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
        .map(|request| serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap())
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

#[test]
fn switch_keeps_the_unsent_draft_and_one_local_return_path() {
    // Desktop flows in FASE_1 and FASE_4: stop, switch between the two catalog
    // entries, edit the second draft, then return. Prepare only, no HTTP or keys.
    let root = tempfile::tempdir().unwrap();
    let config = Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
    for model in [
        "google/gemma-4-26b-a4b-it:free",
        "google/gemma-4-31b-it:free",
    ] {
        let profile = serde_json::from_value(json!({
            "name": "OpenRouter", "provider": "open_router",
            "dialect": "chat_completions", "model": model
        }))
        .unwrap();
        config.save_profile(profile, None, false, false).unwrap();
    }
    let view = config.view();
    let first = view.selected_profile;
    let second = view.profiles[1].profile.id.clone();
    let app = Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap();
    let question = "Uno\nDos\nTres\nCuatro\nCinco\nSeis\nSiete\nOcho\nResponde solo con el número de líneas de la lista anterior.";
    let id = app.prepare(ask(&first, question)).unwrap().id;
    let stopped = app.stop();
    let draft = "Preparar el texto de la próxima tarea";
    let file = crate::attachments::from_pasted_text("Texto pegado", draft.into()).unwrap();
    let file_id = file.id.clone();
    app.add_attachment(file).unwrap();
    let other = app
        .change_chat(
            ChatChange::Switch {
                profile_id: second.clone(),
            },
            draft.into(),
        )
        .unwrap();
    assert!(other.sequence > stopped.sequence);
    assert!(other.turns.is_empty() && other.profile_id.is_none() && other.active_id.is_none());
    assert!(app.prepare_retry(false).is_err());
    assert_eq!(app.config.view().selected_profile, second);
    assert_eq!(other.draft, draft);
    assert_eq!(other.attachments[0].id, file_id);
    assert_eq!(other.previous_chat.unwrap().turn_count, 1);
    app.remove_attachment(&file_id);
    let other_draft = "Cambios en el segundo borrador";
    let swap = |text: &str| {
        app.change_chat(ChatChange::Restore { keep_current: true }, text.into())
            .unwrap()
    };
    let back = swap(other_draft);
    assert_eq!(app.config.view().selected_profile, first);
    assert_eq!(back.draft, draft);
    assert_eq!(back.attachments[0].id, file_id);
    assert_eq!(back.turns[0].id, id);
    let again = swap(draft);
    assert_eq!(again.draft, other_draft);
    assert!(again.attachments.is_empty() && again.turns.is_empty());
    let empty = app
        .change_chat(ChatChange::New, other_draft.into())
        .unwrap();
    assert!(empty.draft.is_empty());
    let recovered = app
        .change_chat(
            ChatChange::Restore {
                keep_current: false,
            },
            String::new(),
        )
        .unwrap();
    assert_eq!(recovered.draft, other_draft);
    assert!(recovered.previous_chat.is_none());
}

#[test]
fn changed_model_must_be_restored_before_returning_to_the_saved_chat() {
    // Reproduce FASE_4's manual connection edit. The only operation on the
    // provider is selecting a model locally, never making a request.
    let root = tempfile::tempdir().unwrap();
    let config = Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
    let profile = serde_json::from_value(json!({
        "name":"OpenAI", "provider":"open_ai", "dialect":"responses", "model":"gpt-4.1"
    }))
    .unwrap();
    let view = config.save_profile(profile, None, false, false).unwrap();
    let original = config.profile(&view.selected_profile).unwrap();
    let app = Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap();
    let draft = "Preparar el texto de la próxima tarea";
    let parked = app.change_chat(ChatChange::New, draft.into()).unwrap();
    let mut edit = original.clone();
    edit.model = "gpt-4.1-mini".into();
    app.config.save_profile(edit, None, false, false).unwrap();
    assert_eq!(app.previous_chat_mismatch().as_deref(), Some("gpt-4.1"));
    let restore = || {
        app.change_chat(
            ChatChange::Restore {
                keep_current: false,
            },
            String::new(),
        )
    };
    assert!(restore().is_err());
    assert_eq!(app.snapshot().sequence, parked.sequence);
    app.config
        .save_profile(original, None, false, false)
        .unwrap();
    assert!(app.previous_chat_mismatch().is_none());
    assert_eq!(restore().unwrap().draft, draft);
}

#[test]
fn exporting_or_regenerating_a_turn_leaves_the_new_draft_out() {
    // The 31B question and answer are the visible exchange observed in FASE_4.
    // Seed just that local completion to check the export and the next request
    // plan. This test never starts a provider, a keychain or a network request.
    let root = tempfile::tempdir().unwrap();
    let config = Config::open_with_language(
        root.path().join("settings.json"),
        Box::new(SessionVault),
        crate::locale::Language::Spanish,
    )
    .unwrap();
    let profile = serde_json::from_value(json!({
        "name":"OpenRouter", "provider":"open_router", "dialect":"chat_completions",
        "model":"google/gemma-4-31b-it:free"
    }))
    .unwrap();
    let view = config.save_profile(profile, None, false, false).unwrap();
    let app = Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap();
    let question = "Contesta en una línea. ¿Cuál es el color de una hoja de trébol sana?";
    let answer = "El color de una hoja de trébol sana es verde.";
    let job = app.prepare(ask(&view.selected_profile, question)).unwrap();
    {
        let mut state = app.state.lock().unwrap();
        state.active = None;
        let turn = state.turns.last_mut().unwrap();
        turn.close_steps();
        turn.state = "complete";
        turn.status = None;
        turn.answer = answer.into();
    }
    let draft = "Mi borrador local no se exporta";
    app.save_draft(draft.into());
    let preview = app.exchange_markdown(&job.id).unwrap();
    assert!(preview.contains(question) && preview.contains(answer));
    assert!(!preview.contains(draft));
    let file = root.path().join("Velt.md");
    app.export_exchange(&job.id, &file).unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), preview);
    let next = app.prepare_regeneration(&job.id).unwrap();
    assert_eq!(next.frozen.input.question, question);
    assert_eq!(next.frozen.profile.id, view.selected_profile);
    let snapshot = app.snapshot();
    assert_eq!(snapshot.draft, draft);
    assert_eq!(snapshot.turns[0].answer, answer);
    assert!(snapshot.turns[1].alternative);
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
        end_call: false,
    });

    let mut deltas = 0usize;
    let mut saw_complete = false;
    while let Ok(ev) = rx.try_recv() {
        match ev {
            TurnLifecycle::Delta { .. } => deltas += 1,
            TurnLifecycle::Complete { id, answer, .. } => {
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
    let app =
        Arc::new(Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap());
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

    mock_http::install_with_status(&[(
        MODEL_URL,
        402,
        r#"{"error":{"message":"Insufficient credits"}}"#,
    )]);
    let err = app
        .test_connection_draft(draft, Some(Secret::new("sk-or-fixture".into())), false)
        .await
        .unwrap_err();
    let _ = mock_http::take_requests();
    assert_eq!(err.0.key, "error.http_credits");
}

#[test]
fn only_voice_turns_with_function_support_offer_hangup() {
    let root = tempfile::tempdir().unwrap();
    let config = Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
    let app = Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap();
    // Same profile and spoken sign-off as live_openrouter_call_sign_off.
    let mut profile: Profile = serde_json::from_value(json!({
        "name":"OpenRouter", "provider":"open_router", "dialect":"chat_completions",
        "model":"openai/gpt-4o-mini", "capabilities":{"functions":true},
        "tools":{"web_search":false}
    }))
    .unwrap();
    let question = input("Gracias, eso es todo.");
    let plan = |profile, voice| {
        app.plan(profile, question.clone(), false, voice)
            .unwrap()
            .tools
    };
    assert_eq!(plan(profile.clone(), true), [Tool::EndCall]);
    assert!(plan(profile.clone(), false).is_empty());
    profile.capabilities.functions = false;
    assert!(plan(profile, true).is_empty());
}

#[test]
fn a_turn_accepts_one_call_to_a_tool_it_allows() {
    use super::tools::validate_call;
    use crate::provider::Call;

    let call = |name: &str| Call {
        id: "1".into(),
        name: name.into(),
        args: json!({"query": "rust"}),
    };
    let rejected =
        |tools: &[Tool], calls: &[Call]| validate_call(tools, calls).err().unwrap().0.key;
    let allowed = [Tool::SearchWeb];
    assert_eq!(
        rejected(&allowed, &[call("search_web"), call("search_web")]),
        "error.one_tool_call"
    );
    assert_eq!(
        rejected(&allowed, &[call("read_file")]),
        "error.tool_permission"
    );
    assert_eq!(
        rejected(&[Tool::HostedSearch], &[call("search_web")]),
        "error.tool_permission"
    );
    let calls = [call("search_web")];
    let (tool, accepted) = validate_call(&allowed, &calls).unwrap();
    assert_eq!(tool, Tool::SearchWeb);
    assert_eq!(accepted.args["query"], "rust");
}

const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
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
    provider_app(root, "open_router", "chat_completions", search, notify)
}

fn provider_app(
    root: &std::path::Path,
    provider: &str,
    dialect: &str,
    search: bool,
    notify: impl Fn(Event) + Send + Sync + 'static,
) -> (Arc<Assistant>, String) {
    let config = Config::open(root.join("settings.json"), Box::new(SessionVault)).unwrap();
    let profile = serde_json::from_value(json!({
        "name":"Fixture", "provider":provider, "dialect":dialect,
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

// VEL-6 voice scenarios. The existing OpenRouter stream fixture isolates the
// application lifecycle here. Actual provider timing is measured in both apps.
const SPOKEN_BLUE: &str = "Responde solamente con la palabra azul.";

#[test]
fn interrupted_voice_turn_only_replays_heard_text_and_ignores_late_receipts() {
    // Fish Duplex Converse, reply.done example. The caller cuts off the
    // question about a drink. Only the acknowledged prefix can be replayed.
    let root = tempfile::tempdir().unwrap();
    let (app, profile) = openrouter_app(root.path(), false, |_| {});
    let voice = |text| Ask {
        voice_mode: true,
        ..ask(&profile, text)
    };
    let job = app.prepare(voice("Can I get a burger meal")).unwrap();
    let heard = "Got it, adding a burger meal.";
    app.state.lock().unwrap().turns.last_mut().unwrap().answer =
        format!("{heard} What drink would you like with that?");
    app.record_voice_delivery(&job.id, heard, true);
    assert!(job.token.is_cancelled());
    assert_eq!(app.turn_answer(&job.id).unwrap(), heard);
    let next = app.prepare(voice(SPOKEN_BLUE)).unwrap();
    let (_, messages, ..) = Assistant::initial_context(&next.frozen, &next.history, &next.id);
    assert_eq!(messages[1]["content"], heard);
    app.record_voice_delivery(&job.id, "", true);
    assert!(!next.token.is_cancelled());
    assert_eq!(app.turn_answer(&job.id).unwrap(), heard);
}

#[tokio::test]
async fn provisional_voice_request_is_invisible_until_claimed_exactly_once() {
    mock_http::install(&[(OPENROUTER_URL, STREAMED_ANSWER)]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile) = openrouter_app(root.path(), false, |_| {});
    app.save_draft("Unsent".into());
    let mut events = app.subscribe_lifecycle();
    let pending = app.preflight_voice(&profile, SPOKEN_BLUE).unwrap();
    eventually(|| (mock_http::pending() == 0).then_some(())).await;
    let sent_by = types::now_ms();
    assert!(app.snapshot().turns.is_empty());
    assert!(app.snapshot().active_id.is_none());
    assert!(app.state.lock().unwrap().history.is_empty());
    assert!(events.try_recv().is_err());

    // Reproduce a reply ready before the visible turn (the 0.0 s receipt).
    eventually(|| (types::now_ms() > sent_by).then_some(())).await;
    let confirmed = Ask {
        voice_mode: true,
        ..ask(&profile, SPOKEN_BLUE)
    };
    app.ask_with_preflight(confirmed, Some(pending))
        .await
        .unwrap();
    eventually(|| app.snapshot().active_id.is_none().then_some(())).await;
    let snapshot = app.snapshot();
    assert_eq!(snapshot.draft, "Unsent");
    assert_eq!(snapshot.turns.len(), 1);
    assert_eq!(snapshot.turns[0].state, "complete");
    assert!(snapshot.turns[0].steps[1].started_ms <= sent_by);
    assert_eq!(
        snapshot.turns[0].steps[0].ended_ms,
        Some(snapshot.turns[0].steps[1].started_ms)
    );
    assert_eq!(app.state.lock().unwrap().history.len(), 1);
    assert_eq!(mock_http::take_requests().len(), 1);
}

#[tokio::test]
async fn revised_voice_input_or_new_chat_discards_the_unread_response() {
    for reset in [false, true] {
        mock_http::install(&[
            (OPENROUTER_URL, STREAMED_ANSWER),
            (OPENROUTER_URL, STREAMED_ANSWER),
        ]);
        let root = tempfile::tempdir().unwrap();
        let (app, profile) = openrouter_app(root.path(), false, |_| {});
        let pending = app.preflight_voice(&profile, SPOKEN_BLUE).unwrap();
        eventually(|| (mock_http::pending() == 1).then_some(())).await;
        let text = if reset {
            app.new_chat();
            SPOKEN_BLUE
        } else {
            "Mejor di solamente rojo."
        };
        let final_turn = Ask {
            voice_mode: true,
            ..ask(&profile, text)
        };
        app.ask_with_preflight(final_turn, Some(pending))
            .await
            .unwrap();
        eventually(|| app.snapshot().active_id.is_none().then_some(())).await;
        let snapshot = app.snapshot();
        assert_eq!(snapshot.turns.len(), 1);
        assert_eq!(snapshot.turns[0].state, "complete");
        assert_eq!(snapshot.turns[0].question, text);
        let requests = mock_http::take_requests();
        assert_eq!(requests.len(), 2);
        assert!(json_body(&requests[1]).to_string().contains(text));
    }
}

#[tokio::test]
async fn hosted_search_cannot_start_before_voice_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let (app, profile) = provider_app(root.path(), "anthropic", "messages", false, |_| {});
    let mut settings = app.config.profile(&profile).unwrap();
    settings.tools.web_search = true;
    settings.tools.search_provider = None;
    settings.capabilities.hosted_search = true;
    app.config
        .save_profile(settings, None, false, false)
        .unwrap();
    assert!(app.preflight_voice(&profile, SPOKEN_BLUE).is_none());
    let confirmed = app
        .prepare(Ask {
            voice_mode: true,
            ..ask(&profile, SPOKEN_BLUE)
        })
        .unwrap();
    assert!(confirmed.frozen.tools.contains(&Tool::HostedSearch));
}

const SEARCH_TOOL_CALL: &str = concat!(
    r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"search_web","arguments":"{\"query\":\"Rust   release notes\"}"}}]}}]}"#,
    "\n\n",
    r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
    "\n\ndata: [DONE]\n\n",
);

#[tokio::test]
async fn cancelling_an_early_turn_never_dispatches_its_search_tool() {
    // Isolate the commit boundary with the search fixture used below. Fish's
    // turn_resumed drops the pending request even if its headers have arrived.
    mock_http::install(&[(OPENROUTER_URL, SEARCH_TOOL_CALL)]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile) = openrouter_app(root.path(), true, |_| {});
    let mut events = app.subscribe_lifecycle();
    let pending = app
        .preflight_voice(&profile, "Find the latest Rust release.")
        .unwrap();
    eventually(|| (mock_http::pending() == 0).then_some(())).await;
    drop(pending);
    tokio::task::yield_now().await;
    assert!(events.try_recv().is_err());
    assert!(app.snapshot().turns.is_empty());
    assert_eq!(mock_http::take_requests().len(), 1);
}

#[tokio::test]
async fn steps_open_and_close_in_order_for_a_searched_turn() {
    const SEARCH_REPLY: &str = r#"{"organic":[{"title":"Rust release notes","link":"https://example.com/releases","snippet":"Official   release\nfixture."}]}"#;
    const ANSWER_REPLY: &str = concat!(
        r#"data: {"choices":[{"delta":{"content":"Release details "},"finish_reason":null}]}"#,
        "\n\n",
        r#"data: {"choices":[{"delta":{"content":"[S1]."},"finish_reason":"stop"}]}"#,
        "\n\ndata: [DONE]\n\n",
    );
    mock_http::install(&[
        (OPENROUTER_URL, SEARCH_TOOL_CALL),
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
    }
}

#[test]
fn steps_stay_within_the_cap_and_merge_repeated_searches() {
    let mut turn = Turn {
        id: "t".into(),
        alternative: false,
        profile_id: "profile".into(),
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
        end_call: false,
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
    assert_eq!(t1.profile_id, main_profile_id);
    assert!(t1.command.is_none());

    // Turn 2: `#toen epítome` mid-chat with follow-ups re-enabled -> runs on Fast Model,
    // strips tools, skips history, skips follow-ups, and keeps main_profile_id route intact!
    app.config.set_follow_ups(true).unwrap();
    let t2 = completed_turn(&app, &main_profile_id, "#toen epítome").await;
    assert_eq!(t2.profile_id, fast_profile_id);
    assert_eq!(t2.question, "epítome");
    let cmd = t2.command.expect("command metadata");
    assert_eq!(cmd.slug, "toen");
    assert!(cmd.isolated);
    assert_eq!(cmd.profile_name.as_deref(), Some("Fast Model"));
    assert!(t2.search_service.is_none());

    // Turn 3: normal follow-up chat continues seamlessly on main_profile_id with Turn 1 history!
    app.config.set_follow_ups(false).unwrap();
    let t3 = completed_turn(&app, &main_profile_id, "Give one more example.").await;
    assert_eq!(t3.profile_id, main_profile_id);
    assert!(t3.command.is_none());

    let requests = mock_http::take_requests();
    assert_eq!(
        requests.len(),
        3,
        "must not fire search or follow-up requests for #toen"
    );

    let cmd_body = json_body(&requests[1]);
    assert_eq!(cmd_body["model"], "fixture/fast-mini");
    assert!(
        cmd_body.get("tools").is_none(),
        "web_search must be stripped"
    );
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

    // UX-22: the missing-key action must edit the isolated command's connection,
    // even though the chat still has a usable key for its main profile.
    let fast = app.config.profile(&fast_profile_id).unwrap();
    app.config.save_profile(fast, None, false, true).unwrap();
    app.ask(ask(&main_profile_id, "#toen epítome"))
        .await
        .unwrap();
    let snapshot = eventually(|| {
        let snapshot = app.snapshot();
        snapshot.active_id.is_none().then_some(snapshot)
    })
    .await;
    let failed = snapshot.turns.last().unwrap();
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.status.as_ref().unwrap().key, "error.key_required");
    assert_eq!(failed.profile_id, fast_profile_id);
    assert_eq!(
        snapshot.profile_id.as_deref(),
        Some(main_profile_id.as_str())
    );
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

#[tokio::test]
async fn pasted_text_is_sent_whole_as_part_of_the_question() {
    mock_http::install(&[
        (OPENROUTER_URL, STREAMED_ANSWER),
        (OPENROUTER_URL, STREAMED_ANSWER),
        (OPENROUTER_URL, STREAMED_ANSWER),
    ]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});
    // Longer than the question field.
    let pasted = format!("{}Último párrafo.", "Línea con tilde.\n".repeat(2_000));
    let paste = || {
        let file = crate::attachments::from_pasted_text("Clipboard text", pasted.clone()).unwrap();
        let view = app.add_attachment(file).unwrap().attachments.remove(0);
        assert!(view.pasted);
        assert_eq!(view.kind, "text");
    };

    // Typed question: the chat shows what was typed and names the text.
    paste();
    let typed = completed_turn(&app, &profile_id, "Resume esto").await;
    assert_eq!(typed.question, "Resume esto");
    assert_eq!(typed.attachments, ["Clipboard text"]);
    assert!(app.snapshot().attachments.is_empty());

    // Nothing typed: the text is the question and the chat shows its start.
    paste();
    let alone = completed_turn(&app, &profile_id, "").await;
    assert!(alone.question.starts_with("Línea con tilde.\n"));
    assert!(alone.question.ends_with('…'));
    assert!(alone.question.chars().count() <= 281);

    // A command works on it, inside the tag that marks its input as data.
    paste();
    let command = completed_turn(&app, &profile_id, "#toen").await;
    assert_eq!(command.command.unwrap().slug, "toen");
    assert_eq!(command.attachments, ["Clipboard text"]);
    assert_eq!(command.question, alone.question);

    let sent: Vec<String> = mock_http::take_requests()
        .iter()
        .map(|request| {
            let body = json_body(request);
            assert!(body.get("tools").is_none(), "nothing is left to read later");
            let message = body["messages"].as_array().unwrap().last().unwrap().clone();
            message["content"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(
        sent,
        [
            format!("Resume esto\n\n{pasted}"),
            pasted.clone(),
            format!("<input>\n{pasted}\n</input>"),
        ]
    );

    // Without pasted text the command still asks for its input.
    let missing = app.ask(ask(&profile_id, "#toen ")).await.err().unwrap();
    assert_eq!(missing.0.key, "error.command_input_required");
}

#[tokio::test]
async fn retrying_a_command_keeps_the_pasted_text() {
    mock_http::install_with_status(&[
        (OPENROUTER_URL, 500, "{}"),
        (OPENROUTER_URL, 200, STREAMED_ANSWER),
    ]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});
    let pasted = "Texto largo. ".repeat(1_500);
    app.add_attachment(
        crate::attachments::from_pasted_text("Clipboard text", pasted.clone()).unwrap(),
    )
    .unwrap();
    let settled = || {
        let mut snapshot = app.snapshot();
        snapshot
            .active_id
            .is_none()
            .then(|| snapshot.turns.pop())
            .flatten()
    };
    app.ask(ask(&profile_id, "#toen Con tono formal"))
        .await
        .unwrap();
    assert_eq!(eventually(settled).await.state, "failed");

    app.retry(false).await.unwrap();
    let retried = eventually(settled).await;
    assert_eq!(retried.state, "complete");
    assert_eq!(retried.question, "Con tono formal");
    assert_eq!(retried.attachments, ["Clipboard text"]);
    let requests = mock_http::take_requests();
    let expected = format!("<input>\nCon tono formal\n\n{pasted}\n</input>");
    for request in &requests {
        let body = json_body(request);
        assert_eq!(body["messages"][1]["content"], json!(expected));
    }
    assert_eq!(requests.len(), 2);
}

#[tokio::test]
async fn question_and_paste_limits_count_what_the_user_sees() {
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});
    // Two bytes per character: the limit is on characters, like the one of the field.
    let full = "á".repeat(16_000);
    app.save_draft(format!("{full}á"));
    assert_eq!(app.snapshot().draft, full);
    let long = app
        .ask(ask(&profile_id, &format!("{full}á")))
        .await
        .err()
        .unwrap();
    assert_eq!(long.0.key, "error.question_size");
    mock_http::install(&[(OPENROUTER_URL, STREAMED_ANSWER)]);
    assert_eq!(
        completed_turn(&app, &profile_id, &full).await.state,
        "complete"
    );

    let paste = |text: &str| crate::attachments::from_pasted_text("Clipboard text", text.into());
    let error = |text: &str| paste(text).err().unwrap().0.key;
    assert_eq!(error(" \n"), "error.clipboard_text");
    assert_eq!(error(&"á".repeat(48 * 1024 + 1)), "error.paste_size");
    assert_eq!(paste("a\0b").unwrap().bytes(), 2);
}

#[tokio::test]
async fn a_catalog_that_fails_says_why() {
    const MODELS_URL: &str = "https://gateway.example/v1/models";
    /// Takes keys and never gives them back, like a keyring locked after saving.
    struct LockedVault;
    impl Vault for LockedVault {
        fn get(&self, _: &str) -> Result<Secret> {
            Err(Error::message("error.vault_locked"))
        }
        fn put(&self, _: &str, _: &str) -> Result<()> {
            Ok(())
        }
        fn remove(&self, _: &str) {}
    }

    let root = tempfile::tempdir().unwrap();
    let config = Config::open(root.path().join("settings.json"), Box::new(LockedVault)).unwrap();
    let draft: Profile = serde_json::from_value(json!({
        "name": "Gateway", "provider": "compatible", "dialect": "chat_completions",
        "model": "local", "base_url": "https://gateway.example/v1"
    }))
    .unwrap();
    let saved = config
        .save_profile(draft, Some(Secret::new("saved-key".into())), false, false)
        .unwrap()
        .profiles
        .remove(0)
        .profile;
    let app =
        Arc::new(Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap());
    let list_from = async |profile: &Profile, typed: Option<&str>, status: u16, body| {
        mock_http::install_with_status(&[(MODELS_URL, status, body)]);
        let typed = typed.map(|key| Secret::new(key.into()));
        let listed = app.list_models(profile.clone(), typed, false).await;
        mock_http::take_requests();
        listed.map_err(|error| error.0.key)
    };
    let list = async |typed, status, body| list_from(&saved, typed, status, body).await;

    for (status, body, key) in [
        (401, "{}", "error.http_auth"),
        (404, "{}", "error.http_not_found"),
        (500, "{}", "error.http_service"),
        (200, "<html>", "error.response_json"),
    ] {
        assert_eq!(
            list(Some("typed-key"), status, body).await.unwrap_err(),
            key
        );
    }
    // The saved key can't be read. A server that asks for one gets the reason; an open one still lists.
    assert_eq!(
        list(None, 401, "{}").await.unwrap_err(),
        "error.vault_locked"
    );
    assert_eq!(
        list(None, 404, "{}").await.unwrap_err(),
        "error.http_not_found"
    );
    let open = list(None, 200, r#"{"data":[{"id":"local"}]}"#)
        .await
        .unwrap();
    assert_eq!(open[0].id, "local");
    // A connection that isn't saved yet has no key at all.
    let mut unsaved = saved.clone();
    unsaved.id.clear();
    let missing = list_from(&unsaved, None, 401, "{}").await.unwrap_err();
    assert_eq!(missing, "error.key_required");
}

/// A text file of `bytes`, with its own first and last lines.
fn text_file(name: &str, bytes: usize) -> crate::attachments::Attachment {
    let (first, last) = (
        format!("First line of {name}\n"),
        format!("Last line of {name}"),
    );
    let filler = "Línea con tilde.\n";
    let lines = (bytes - first.len() - last.len()) / filler.len();
    let mut text = first + &filler.repeat(lines);
    text.push_str(&"x".repeat(bytes - text.len() - last.len()));
    text.push_str(&last);
    assert_eq!(text.len(), bytes);
    crate::attachments::from_text(name, text).unwrap()
}

fn text_of(file: &crate::attachments::Attachment) -> String {
    let crate::attachments::Content::Text(text) = &file.content else {
        panic!("a text file");
    };
    text.clone()
}

/// The text of each message after the system one, for a request in the Chat Completions format.
fn sent_messages(request: &reqwest::Request) -> Vec<String> {
    let body = json_body(request);
    assert!(body.get("tools").is_none(), "nothing is left to read later");
    body["messages"].as_array().unwrap()[1..]
        .iter()
        .map(|message| message["content"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn text_files_are_sent_whole_and_stay_for_the_next_questions() {
    mock_http::install(&[(OPENROUTER_URL, STREAMED_ANSWER); 4]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});
    let attach_full = |round: usize| {
        let files: Vec<_> = (1..=crate::attachments::MAX_ATTACHMENTS)
            .map(|n| {
                text_file(
                    &format!("log-{round}-{n}.txt"),
                    crate::attachments::MAX_TEXT_BYTES,
                )
            })
            .collect();
        let texts: Vec<String> = files.iter().map(text_of).collect();
        app.add_attachments(files).unwrap();
        texts
    };

    // Every file at its limit, and still there for the question that follows.
    let first = attach_full(1);
    let turn = completed_turn(&app, &profile_id, "Compara los cuatro").await;
    assert_eq!(turn.attachments.len(), first.len());
    completed_turn(&app, &profile_id, "¿Y el último?").await;
    assert!(!app.snapshot().context_trimmed);

    // As much text again does not fit with the earlier one: the oldest goes, and the chat says so.
    let second = attach_full(2);
    completed_turn(&app, &profile_id, "Ahora estos").await;
    assert!(app.snapshot().context_trimmed);
    completed_turn(&app, &profile_id, "¿Y el último de estos?").await;

    let requests = mock_http::take_requests();
    let sent: Vec<_> = requests.iter().map(sent_messages).collect();
    let question = |typed: &str, round: usize, texts: &[String]| {
        let files: String = texts
            .iter()
            .enumerate()
            .map(|(index, text)| {
                let name = format!("log-{round}-{}.txt", index + 1);
                format!("\n\nText attachment {name}:\n{text}\n[End of {name}]")
            })
            .collect();
        format!("{typed}{files}")
    };
    let asked = question("Compara los cuatro", 1, &first);
    let answer = "A direct answer.";
    assert!(sent[0] == [asked.as_str()]);
    assert!(sent[1] == [asked.as_str(), answer, "¿Y el último?"]);
    // The question without files is newer than the full one, but nothing older than it is kept.
    let asked = question("Ahora estos", 2, &second);
    assert!(sent[2] == ["¿Y el último?", answer, &asked]);
    assert!(
        sent[3]
            == [
                "¿Y el último?",
                answer,
                &asked,
                answer,
                "¿Y el último de estos?"
            ]
    );
}

#[tokio::test]
async fn anthropic_finds_a_long_file_in_its_cache_on_the_next_question() {
    const TOOL_REPLY: &str = concat!(
        r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"search_web","input":{}}}"#,
        "\n\n",
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"query\":\"Rust release notes\"}"}}"#,
        "\n\n",
        r#"data: {"type":"content_block_stop","index":0}"#,
        "\n\n",
        r#"data: {"type":"message_delta","delta":{"stop_reason":"tool_use"}}"#,
        "\n\n",
        r#"data: {"type":"message_stop"}"#,
        "\n\n",
    );
    const SEARCH_REPLY: &str = r#"{"organic":[{"title":"Rust release notes","link":"https://example.com/releases","snippet":"Official release fixture."}]}"#;
    const ANSWER_REPLY: &str = concat!(
        r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":"It is current [S1]."}}"#,
        "\n\n",
        r#"data: {"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#,
        "\n\n",
        r#"data: {"type":"message_stop"}"#,
        "\n\n",
    );
    mock_http::install(&[
        (ANTHROPIC_URL, TOOL_REPLY),
        (SERPER_URL, SEARCH_REPLY),
        (ANTHROPIC_URL, ANSWER_REPLY),
        (ANTHROPIC_URL, ANSWER_REPLY),
    ]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = provider_app(root.path(), "anthropic", "messages", true, |_| {});
    app.add_attachment(text_file("changes.log", 20 * 1024))
        .unwrap();
    completed_turn(&app, &profile_id, "¿Está al día?").await;
    completed_turn(&app, &profile_id, "¿Y qué cambió?").await;

    let requests = mock_http::take_requests();
    let [asked, answered, followed] = [0, 2, 3].map(|index| json_body(&requests[index]));
    let marked = &asked["messages"][0]["content"][0];
    assert_eq!(marked["cache_control"], json!({"type":"ephemeral"}));
    assert!(marked["text"].as_str().unwrap().contains("changes.log"));

    // Everything up to the end of the file is what the first request left in the cache.
    for part in ["model", "system", "tools", "tool_choice"] {
        assert_eq!(followed[part], asked[part], "{part}");
    }
    let question = followed["messages"][0]["content"].as_array().unwrap();
    assert!(question[0] == *marked);
    let evidence = question[1]["text"].as_str().unwrap();
    assert!(evidence.contains("https://example.com/releases"));

    // The answer written from the search has the tools off, so it could not read it nor leave it.
    assert_eq!(answered["tool_choice"], json!({"type":"none"}));
    for (body, marks) in [(&asked, 1), (&answered, 0), (&followed, 1)] {
        assert_eq!(body.to_string().matches("cache_control").count(), marks);
    }
}

#[tokio::test]
async fn a_chat_without_files_is_trimmed_by_its_answers() {
    // Three answers that together go over the limit of the text that is not the person's.
    let long_answer = "a".repeat(types::REPLAY_TEXT_BYTES * 2 / 5);
    let reply: &'static str = Box::leak(
        format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"content":long_answer},"finish_reason":"stop"}]})
        )
        .into_boxed_str(),
    );
    mock_http::install(&[(OPENROUTER_URL, reply); 4]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});
    for (question, trimmed) in [
        ("Uno", false),
        ("Dos", false),
        ("Tres", false),
        ("Cuatro", true),
    ] {
        completed_turn(&app, &profile_id, question).await;
        assert_eq!(app.snapshot().context_trimmed, trimmed, "{question}");
    }
    let requests = mock_http::take_requests();
    let long_answer = long_answer.as_str();
    assert!(sent_messages(&requests[3]) == ["Dos", long_answer, "Tres", long_answer, "Cuatro"]);
}

#[tokio::test]
async fn a_long_question_that_fails_says_that_the_length_may_be_the_cause() {
    use super::runner::explain_length;

    mock_http::install_with_status(&[
        (OPENROUTER_URL, 400, "{}"),
        (OPENROUTER_URL, 400, "{}"),
        (OPENROUTER_URL, 200, STREAMED_ANSWER),
        (OPENROUTER_URL, 413, "{}"),
    ]);
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = openrouter_app(root.path(), false, |_| {});
    let status = async |question: &str| {
        app.ask(ask(&profile_id, question)).await.unwrap();
        let turn = eventually(|| {
            let mut snapshot = app.snapshot();
            snapshot
                .active_id
                .is_none()
                .then(|| snapshot.turns.pop())
                .flatten()
        })
        .await;
        turn.status.map(|status| status.key)
    };
    assert_eq!(status("Hola").await, Some("error.http_parameters"));
    let attach = || app.add_attachment(text_file("log.txt", 20 * 1024)).unwrap();
    attach();
    assert_eq!(
        status("Resume el archivo").await,
        Some("error.context_size")
    );
    // The text of earlier questions counts as well: it goes in the same request.
    attach();
    assert_eq!(status("Resume el archivo").await, None);
    assert_eq!(status("¿Y el final?").await, Some("error.context_size"));
    mock_http::take_requests();

    let explained =
        |key: &'static str, bytes: usize| explain_length(Error::message(key), bytes).0.key;
    let long = 64 * 1024;
    assert_eq!(
        explained("error.network_timeout", long),
        "error.context_time"
    );
    assert_eq!(
        explained("error.network_timeout", 1024),
        "error.network_timeout"
    );
    for unrelated in [
        "error.http_auth",
        "error.http_rate",
        "error.network_connect",
    ] {
        assert_eq!(explained(unrelated, long), unrelated);
    }
}

/// What Claude writes with its reasoning first, signed apart from every other reply. With a search, it
/// asks for one instead of answering.
fn signed_reply(dialect: &str, signature: &str, search: bool) -> &'static str {
    let arguments = r#"{"query":"Rust release notes"}"#;
    let events = if dialect == "messages" {
        let (block, stop_reason) = if search {
            let query: Value = serde_json::from_str(arguments).unwrap();
            let call = json!({"type":"tool_use","id":"call_1","name":"search_web","input":query});
            (call, "tool_use")
        } else {
            (json!({"type":"text","text":"Una respuesta."}), "end_turn")
        };
        let reasoning = json!({"type":"thinking","thinking":"","signature":signature});
        vec![
            json!({"type":"content_block_start","index":0,"content_block":reasoning}),
            json!({"type":"content_block_start","index":1,"content_block":block}),
            json!({"type":"message_delta","delta":{"stop_reason":stop_reason}}),
            json!({"type":"message_stop"}),
        ]
    } else {
        let (mut delta, finish_reason) = if search {
            let call = json!({"index":0,"id":"call_1","type":"function","function":{"name":"search_web","arguments":arguments}});
            (json!({"tool_calls":[call]}), "tool_calls")
        } else {
            (json!({"content":"Una respuesta."}), "stop")
        };
        delta["reasoning_details"] =
            json!([{"type":"reasoning.text","text":"","signature":signature,"index":0}]);
        vec![json!({"choices":[{"delta":delta,"finish_reason":finish_reason}]})]
    };
    let body: String = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    Box::leak(body.into_boxed_str())
}

/// Each piece of signed reasoning in a request, with everything it is tied to: the instructions, the
/// tools, all that comes before it and the piece before it. The marks for the cache don't count.
fn signed_reasoning(body: &Value) -> Vec<(String, Value)> {
    let mut before = vec![json!([body["system"], body["tools"]])];
    let mut signed: Vec<(String, Value)> = vec![];
    for message in body["messages"].as_array().unwrap() {
        let mut message = message.clone();
        let mut pieces = vec![];
        if let Some(details) = message.as_object_mut().unwrap().remove("reasoning_details") {
            pieces.extend(details.as_array().unwrap().iter().cloned());
        }
        match message["content"].as_array() {
            Some(blocks) => pieces.extend(blocks.iter().cloned()),
            None => pieces.push(message.clone()),
        }
        for mut piece in pieces {
            if let Some(signature) = piece["signature"].as_str() {
                let previous = signed.last().map(|(signature, _)| signature);
                let tied_to = json!([before, previous]);
                signed.push((signature.to_owned(), tied_to));
            } else {
                piece.as_object_mut().unwrap().remove("cache_control");
                before.push(json!([message["role"], piece]));
            }
        }
    }
    signed
}

/// The reasoning that each request sends back. Fails where Claude refuses the request: a piece goes back
/// only after exactly what it was written after.
/// https://platform.claude.com/docs/en/build-with-claude/preserved-thinking/prefix-checks
fn accepted_reasoning(requests: &[Value], replies: &[&str]) -> Vec<Vec<String>> {
    assert_eq!(requests.len(), replies.len());
    let mut written = std::collections::HashMap::new();
    let mut sent_back = vec![];
    for (request, reply) in requests.iter().zip(replies) {
        let mut conversation = request.clone();
        conversation["messages"]
            .as_array_mut()
            .unwrap()
            .push(json!({"role":"assistant","content":[{"signature":reply}]}));
        let mut signed = signed_reasoning(&conversation);
        let (reply, tied_to) = signed.pop().unwrap();
        for (signature, now) in &signed {
            assert!(
                written[signature] == *now,
                "the reasoning of reply {signature} is bound to a different conversation than the one that asks for reply {reply}"
            );
        }
        written.insert(reply, tied_to);
        sent_back.push(signed.into_iter().map(|(signature, _)| signature).collect());
    }
    sent_back
}

#[tokio::test]
async fn claude_gets_its_reasoning_back_only_after_what_it_was_written_after() {
    const SEARCH_REPLY: &str = r#"{"organic":[{"title":"Rust release notes","link":"https://example.com/releases","snippet":"Official release fixture."}]}"#;
    let replies = [
        "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
    ];
    for (provider, dialect, url) in [
        ("anthropic", "messages", ANTHROPIC_URL),
        ("open_router", "chat_completions", OPENROUTER_URL),
    ] {
        let mut responses: Vec<_> = replies
            .iter()
            .map(|signature| (url, signed_reply(dialect, signature, *signature == "12")))
            .collect();
        responses.insert(12, (SERPER_URL, SEARCH_REPLY));
        mock_http::install(&responses);
        let root = tempfile::tempdir().unwrap();
        let (app, profile_id) = provider_app(root.path(), provider, dialect, true, |_| {});
        let command = json!({
            "slug":"breve", "description":"Una línea", "prompt":"Responde en una línea.",
            "web_search":"inherit", "context_mode":"thread"
        });
        app.commands
            .save(serde_json::from_value(command).unwrap())
            .unwrap();
        let spoken = |question: &str| Ask {
            voice_mode: true,
            ..ask(&profile_id, question)
        };
        let configure = |change: fn(&mut Profile)| {
            let mut profile = app.config.profile(&profile_id).unwrap();
            change(&mut profile);
            app.config
                .save_profile(profile, None, false, false)
                .unwrap();
        };

        completed_turn(&app, &profile_id, "Uno").await;
        completed_turn(&app, &profile_id, "Dos").await;
        completed_ask(&app, spoken("Tres")).await;
        completed_ask(&app, spoken("Cuatro")).await;
        completed_turn(&app, &profile_id, "Cinco").await;
        configure(|profile| profile.tools.web_search = false);
        completed_turn(&app, &profile_id, "Seis").await;
        completed_turn(&app, &profile_id, "Siete").await;
        configure(|profile| profile.tools.web_search = true);
        completed_turn(&app, &profile_id, "Ocho").await;
        completed_turn(&app, &profile_id, "#breve Nueve").await;
        completed_turn(&app, &profile_id, "Diez").await;
        let mut audio = app.config.audio_settings();
        audio.expressive_cues = true;
        app.config.save_audio_settings(audio).unwrap();
        completed_ask(&app, spoken("Once")).await;
        let searched = completed_turn(&app, &profile_id, "Doce").await;
        assert_eq!(searched.citations.len(), 1);
        completed_turn(&app, &profile_id, "Trece").await;
        configure(|profile| profile.capabilities.vision = true);
        let image = crate::attachments::from_rgba(2, 2, vec![255; 16]).unwrap();
        app.add_attachment(image).unwrap();
        completed_turn(&app, &profile_id, "Catorce").await;
        completed_turn(&app, &profile_id, "Quince").await;

        let requests: Vec<_> = mock_http::take_requests()
            .iter()
            .filter(|request| request.url().as_str() == url)
            .map(json_body)
            .collect();
        let expected: [&[&str]; 16] = [
            &[],
            &["1"],
            // A call, then typing again: each side gets back its own.
            &[],
            &["3"],
            &["1", "2"],
            // Without search and with it again.
            &[],
            &["6"],
            &["1", "2", "5"],
            // A command brings its own instructions.
            &[],
            &["1", "2", "5", "8"],
            // A call with other instructions than the first one.
            &[],
            // A search: its reasoning goes back while it is open, and not after its answer.
            &["1", "2", "5", "8", "10"],
            &["1", "2", "5", "8", "10", "12"],
            &["1", "2", "5", "8", "10"],
            // An image, when the model can't search with it: the same as without search.
            &["6", "7"],
            &["1", "2", "5", "8", "10", "14"],
        ];
        assert_eq!(accepted_reasoning(&requests, &replies), expected);
        // Only the reasoning is left out: the questions and answers are always there.
        let last = requests.last().unwrap()["messages"].to_string();
        assert_eq!(last.matches("Una respuesta.").count(), 14, "{provider}");
    }
}

#[tokio::test]
async fn claude_does_not_get_back_the_reasoning_that_followed_a_trimmed_question() {
    let replies = ["1", "2", "3", "4"];
    mock_http::install(
        &replies.map(|signature| (ANTHROPIC_URL, signed_reply("messages", signature, false))),
    );
    let root = tempfile::tempdir().unwrap();
    let (app, profile_id) = provider_app(root.path(), "anthropic", "messages", false, |_| {});
    let attach_full = || {
        let files = (1..=crate::attachments::MAX_ATTACHMENTS)
            .map(|n| text_file(&format!("{n}.txt"), crate::attachments::MAX_TEXT_BYTES))
            .collect();
        app.add_attachments(files).unwrap();
    };
    attach_full();
    completed_turn(&app, &profile_id, "Uno").await;
    completed_turn(&app, &profile_id, "Dos").await;
    // The files of the first question don't fit any more, so the chat starts at the second.
    attach_full();
    completed_turn(&app, &profile_id, "Tres").await;
    assert!(app.snapshot().context_trimmed);
    completed_turn(&app, &profile_id, "Cuatro").await;

    let requests: Vec<_> = mock_http::take_requests().iter().map(json_body).collect();
    let expected: [&[&str]; 4] = [&[], &["1"], &[], &["3"]];
    assert_eq!(accepted_reasoning(&requests, &replies), expected);
    let messages = |index: usize| requests[index]["messages"].as_array().unwrap().len();
    assert_eq!([0, 1, 2, 3].map(messages), [1, 3, 3, 5]);
}
