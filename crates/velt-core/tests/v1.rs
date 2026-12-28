mod common;

use common::TestVault;
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use velt_core::{
    Error, attachments,
    audio::DictationShortcut,
    config::{
        Appearance, Auth, Config, DEFAULT_SHORTCUT, Dialect, Profile, Provider, SearchProvider,
        Secret, TextSize, Vault,
    },
    locale::{Language, Message},
    provider::{self, Input, ToolChoice},
    skills::Skills,
};

fn compatible(base: &str) -> Profile {
    serde_json::from_value(json!({
        "name":"Fixture", "provider":"compatible", "dialect":"chat_completions",
        "model":"fixture", "base_url":base, "auth":"header", "key_header":"Ocp-Apim-Subscription-Key"
    })).unwrap()
}

#[test]
fn keys_are_destroyed_on_replacement_and_bound_to_endpoint() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    let vault = TestVault::default();
    let config = Config::open(path.clone(), Box::new(vault.clone())).unwrap();
    let view = config
        .save_profile(
            compatible("https://gateway.example/proxy/v1/"),
            Some(Secret::new("synthetic-key".to_owned())),
            false,
            false,
        )
        .unwrap();
    let id = &view.selected_profile;
    let profile = config.profile(id).unwrap();
    assert_eq!(
        profile.endpoint().unwrap().as_str(),
        "https://gateway.example/proxy/v1/chat/completions"
    );
    assert_eq!(profile.key_header, "ocp-apim-subscription-key");
    let wire = serde_json::to_string(&view).unwrap();
    assert!(!wire.contains("synthetic-key") && !wire.contains("\"credential\""));
    assert!(!fs::read_to_string(&path).unwrap().contains("synthetic-key"));
    assert_eq!(
        config.inference_key(&profile).unwrap().unwrap().as_str(),
        "synthetic-key"
    );
    let mut edited: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edited["profiles"][0]["base_url"] = json!("https://gateway.example/other-tenant/v1");
    fs::write(&path, serde_json::to_vec(&edited).unwrap()).unwrap();
    let reloaded = Config::open(path, Box::new(vault.clone())).unwrap();
    assert!(
        reloaded
            .inference_key(&reloaded.profile(id).unwrap())
            .is_err()
    );

    config
        .save_profile(
            profile.clone(),
            Some(Secret::new("rotated-key".into())),
            false,
            false,
        )
        .unwrap();
    assert_eq!(vault.0.lock().unwrap().len(), 1);
    assert_eq!(
        config.inference_key(&profile).unwrap().unwrap().as_str(),
        "rotated-key"
    );
    config
        .save_search_key(
            SearchProvider::Brave,
            Some(Secret::new("search-key".into())),
            true,
        )
        .unwrap();
    assert_eq!(
        config.search_key(SearchProvider::Brave).unwrap().as_str(),
        "search-key"
    );
    assert_eq!(
        config.inference_key(&profile).unwrap().unwrap().as_str(),
        "rotated-key"
    );
    config.remove_profile(id).unwrap();
    assert!(vault.0.lock().unwrap().is_empty());
}

#[test]
fn search_keys_migrate_brave_and_remain_bound_to_their_provider() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    let vault = TestVault::default();
    let reference = "00000000-0000-4000-8000-000000000001_brave-search";
    vault.put(reference, "legacy-brave-key").unwrap();
    fs::write(
        &path,
        json!({ "version": 1, "brave_credential": reference }).to_string(),
    )
    .unwrap();
    let config = Config::open(path.clone(), Box::new(vault.clone())).unwrap();
    assert_eq!(
        config.search_key(SearchProvider::Brave).unwrap().as_str(),
        "legacy-brave-key"
    );
    assert_eq!(
        config.view().search_key_states[&SearchProvider::Brave],
        "saved"
    );
    assert!(config.search_key(SearchProvider::Exa).is_err());

    let view = config
        .save_search_key(
            SearchProvider::Exa,
            Some(Secret::new("exa-key".into())),
            false,
        )
        .unwrap();
    config
        .save_search_key(
            SearchProvider::Tavily,
            Some(Secret::new("tavily-key".into())),
            true,
        )
        .unwrap();
    assert!(!serde_json::to_string(&view).unwrap().contains(reference));
    let raw = fs::read_to_string(&path).unwrap();
    assert!(
        !raw.contains("exa-key")
            && !raw.contains("tavily-key")
            && !raw.contains("brave_credential")
    );
    let mut settings: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(settings["search_credentials"]["brave"], reference);
    settings["search_credentials"]["serper"] = settings["search_credentials"]["exa"].clone();
    fs::write(&path, settings.to_string()).unwrap();

    let reopened = Config::open(path, Box::new(vault.clone())).unwrap();
    assert_eq!(
        reopened.search_key(SearchProvider::Exa).unwrap().as_str(),
        "exa-key"
    );
    assert!(reopened.search_key(SearchProvider::Serper).is_err());
    assert!(reopened.search_key(SearchProvider::Tavily).is_err());
    reopened
        .save_search_key(SearchProvider::Exa, None, false)
        .unwrap();
    assert_eq!(vault.0.lock().unwrap().len(), 1);
    assert_eq!(
        reopened.search_key(SearchProvider::Brave).unwrap().as_str(),
        "legacy-brave-key"
    );
}

#[test]
fn connections_saved_with_the_former_reading_switch_still_open() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    let mut profile = serde_json::to_value(compatible("https://gateway.example/v1")).unwrap();
    profile["id"] = json!("00000000-0000-4000-8000-000000000001");
    profile["tools"] = json!({
        "web_search": false, "read_attachment": true, "search_provider": "exa"
    });
    fs::write(
        &path,
        json!({ "version": 1, "profiles": [profile] }).to_string(),
    )
    .unwrap();
    let config = Config::open(path.clone(), Box::new(TestVault::default())).unwrap();
    let opened = &config.view().profiles[0].profile;
    assert!(!opened.tools.web_search);
    assert_eq!(opened.tools.search_provider, Some(SearchProvider::Exa));

    config.set_follow_ups(true).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("web_search") && !raw.contains("read_attachment"));
}

#[test]
fn image_input_and_user_skill_workflow_use_each_dialect() {
    let root = tempfile::tempdir().unwrap();
    let skills = Skills::new(root.path().join("skills"));
    let markdown = "---\nname: release-notes\ndescription: Summarize release notes.\nallowed-tools: shell\n---\n\nExplain the current release.\n";
    let summary = skills.save(markdown, None, true).unwrap();
    let reference = root.path().join("context.md");
    fs::write(&reference, "# Context\nA short note.").unwrap();
    skills.add_reference(&summary.name, &reference).unwrap();
    assert!(
        skills
            .select(&summary.name, &["../../settings.json".into()])
            .is_err()
    );
    assert!(skills.save(markdown, Some("old-revision"), true).is_err());
    let selection = skills
        .select(&summary.name, &["context.md".into()])
        .unwrap();
    let image = attachments::from_rgba(2, 1, vec![255; 8]).unwrap();
    assert!(
        image
            .view()
            .preview
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    let input = Input {
        question: "What is shown?".into(),
        attachments: vec![Arc::new(image)],
        skill: Some(Arc::new(selection)),
        evidence: vec![],
    };
    for (dialect, image_type) in [
        (Dialect::Responses, "input_image"),
        (Dialect::Messages, "image"),
        (Dialect::ChatCompletions, "image_url"),
    ] {
        let message = input.message(dialect);
        assert_eq!(message["role"], "user");
        assert_eq!(message["content"][0]["type"], image_type);
        assert!(
            message["content"][1]["text"]
                .as_str()
                .unwrap()
                .contains("A short note.")
        );
    }
    let mut profile = compatible("https://gateway.example/v1");
    profile.normalize().unwrap();
    let body = provider::body(
        &profile,
        &[input.message(profile.dialect)],
        &[],
        ToolChoice::None,
    );
    assert!(body.get("tools").is_none() && body.get("store").is_none());
    assert!(attachments::from_rgba(4096, 4096, vec![]).is_err());
}

#[test]
fn configuration_rejects_redirect_like_bases_and_reserved_headers() {
    let mut insecure = compatible("http://gateway.example/v1");
    assert!(insecure.normalize().is_err());
    let mut query = compatible("https://gateway.example/v1?token=secret");
    assert!(query.normalize().is_err());
    let mut header = compatible("https://gateway.example/v1");
    header.key_header = "Host".into();
    assert!(header.normalize().is_err());
    assert!(provider::safe_url("file:///etc/hosts").is_none());
}

#[test]
fn catalog_accepts_unsaved_drafts_and_keeps_saved_keys_bound_to_their_route() {
    let directory = tempfile::tempdir().unwrap();
    let vault = TestVault::default();
    let config = Config::open(
        directory.path().join("settings.json"),
        Box::new(vault.clone()),
    )
    .unwrap();
    let mut draft = compatible("https://gateway.example/tenant/v1/");
    draft.model.clear();
    draft.name.clear();
    let (route, key) = config
        .catalog_connection(draft, Some(Secret::new("draft-key".into())), false)
        .unwrap();
    assert_eq!(
        route.models_endpoint().unwrap().as_str(),
        "https://gateway.example/tenant/v1/models"
    );
    assert_eq!(route.key_header, "ocp-apim-subscription-key");
    assert_eq!(key.unwrap().unwrap().as_str(), "draft-key");
    assert!(config.view().profiles.is_empty() && vault.0.lock().unwrap().is_empty());

    let view = config
        .save_profile(
            compatible("https://gateway.example/tenant/v1"),
            Some(Secret::new("saved-key".into())),
            false,
            false,
        )
        .unwrap();
    let mut draft = config.profile(&view.selected_profile).unwrap();
    draft.model.clear();
    let (_, key) = config
        .catalog_connection(draft.clone(), None, false)
        .unwrap();
    assert_eq!(key.unwrap().unwrap().as_str(), "saved-key");
    let (_, key) = config
        .catalog_connection(draft.clone(), None, true)
        .unwrap();
    assert!(key.unwrap().is_none());
    draft.base_url = "https://gateway.example/other-tenant/v1".into();
    let (_, key) = config.catalog_connection(draft, None, false).unwrap();
    assert!(key.unwrap().is_none());
}

#[test]
fn openrouter_preset_uses_bearer_chat_completions_and_its_model_catalog() {
    let mut profile: Profile = serde_json::from_value(json!({
        "provider": "open_router",
        "name": "OpenRouter",
        "model": "vendor/model",
        "dialect": "responses",
        "auth": "none",
        "base_url": "https://custom.example",
        "capabilities": { "hosted_search": true }
    }))
    .unwrap();
    profile.normalize().unwrap();
    assert_eq!(profile.provider, Provider::OpenRouter);
    assert_eq!(profile.auth, Auth::Bearer);
    assert_eq!(profile.dialect, Dialect::ChatCompletions);
    assert_eq!(
        profile.endpoint().unwrap().as_str(),
        "https://openrouter.ai/api/v1/chat/completions"
    );
    assert_eq!(
        profile.models_endpoint().unwrap().as_str(),
        "https://openrouter.ai/api/v1/models"
    );
    assert!(!profile.capabilities.hosted_search);
    assert_eq!(
        provider::body(&profile, &[], &[], ToolChoice::None)["model"],
        "vendor/model"
    );
}

#[test]
fn desktop_defaults_only_apply_before_the_first_save() {
    // First-run flow, Spanish desktop, then General → Text size and a different OS locale.
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    let vault = TestVault::default();
    let open = |language| {
        Config::open_with_language(path.clone(), Box::new(vault.clone()), language).unwrap()
    };
    let app = open(Language::Spanish);
    let settings = app.view();
    assert_eq!(settings.language, Language::Spanish);
    assert_eq!(settings.text_size, TextSize::Standard);
    assert_eq!(
        settings.audio.dictation_shortcut,
        DictationShortcut::Disabled
    );
    app.set_text_size(TextSize::Larger).unwrap();
    let saved = open(Language::English).view();
    assert_eq!(saved.text_size, TextSize::Larger);
    assert_eq!(saved.language, Language::Spanish);
    assert_eq!(saved.audio.dictation_shortcut, DictationShortcut::Disabled);
    // An isolated 0.1.9 startup rejected "disabled" inside audio. Its v1
    // reader understands the original shortcut and ignores top-level additions.
    let disk: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(disk["audio"]["dictation_shortcut"], "primary_shift_v");
    assert!(!saved.notify_when_hidden && !saved.hold_answer_start);
    app.set_hold_answer_start(true).unwrap();
    app.set_notify_when_hidden(true).unwrap();
    let mut audio = saved.audio;
    audio.dictation_shortcut = DictationShortcut::F8;
    app.save_audio_settings(audio.clone()).unwrap();
    audio.dictation_shortcut = DictationShortcut::Disabled;
    app.save_audio_settings(audio).unwrap();
    let reopened = open(Language::English);
    let disk: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(disk["audio"]["dictation_shortcut"], "f8");
    assert_eq!(
        reopened.audio_settings().dictation_shortcut,
        DictationShortcut::Disabled
    );
    assert!(reopened.notify_when_hidden() && reopened.view().hold_answer_start);
    reopened.set_notify_when_hidden(false).unwrap();
    assert!(!open(Language::Spanish).notify_when_hidden());
}

#[test]
fn second_openrouter_model_can_share_a_session_key_only_on_the_same_service() {
    // Both model identifiers came from the desktop catalog flow in FASE_3.md.
    // TestVault isolates OS storage. The secret is a sentinel, never a provider credential.
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    let vault = TestVault::default();
    let config = Config::open(path.clone(), Box::new(vault.clone())).unwrap();
    let mut profile: Profile = serde_json::from_value(json!({
        "name": "OpenRouter", "provider": "open_router", "dialect": "chat_completions",
        "model": "google/gemma-4-26b-a4b-it:free"
    }))
    .unwrap();
    let key = "session-only-sentinel";
    let first = config
        .save_profile(profile.clone(), Some(Secret::new(key.into())), true, false)
        .unwrap()
        .selected_profile;
    profile.model = "google/gemma-4-31b-it:free".into();
    let mut different = profile.clone();
    different.provider = Provider::Anthropic;
    assert!(
        config
            .add_model_with_session_key(different, &first)
            .is_err()
    );
    let view = config.add_model_with_session_key(profile, &first).unwrap();
    assert_eq!(view.profiles.len(), 2);
    let second = &view.profiles[1];
    assert_eq!(second.key_state, "session");
    assert_eq!(view.selected_profile, first);
    assert_eq!(
        config
            .inference_key(&second.profile)
            .unwrap()
            .unwrap()
            .as_str(),
        key
    );
    assert!(!serde_json::to_string(&view).unwrap().contains(key));
    assert!(!fs::read_to_string(&path).unwrap().contains(key));
    assert!(vault.0.lock().unwrap().is_empty());
    let reopened = Config::open(path, Box::new(vault)).unwrap().view();
    assert!(reopened.profiles.iter().all(|p| p.key_state == "missing"));
}

#[test]
fn old_settings_default_to_english_and_preserve_profiles_when_language_changes() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    let vault = TestVault::default();
    let id = "00000000-0000-4000-8000-000000000001";
    fs::write(
        &path,
        json!({
            "version": 1,
            "selected_profile": id,
            "profiles": [{
                "id": id, "name": "Fixture", "provider": "open_ai",
                "dialect": "responses", "model": "fixture"
            }]
        })
        .to_string(),
    )
    .unwrap();
    let config = Config::open(path.clone(), Box::new(vault.clone())).unwrap();
    assert_eq!(config.language(), Language::English);
    assert_eq!(
        config.view().audio.dictation_shortcut,
        DictationShortcut::PrimaryShiftV
    );
    let before = config.profile(id).unwrap();
    let view = config.set_language(Language::Spanish).unwrap();
    assert_eq!(view.language, Language::Spanish);
    assert_eq!(view.selected_profile, id);
    let reopened = Config::open(path, Box::new(vault)).unwrap();
    assert_eq!(reopened.language(), Language::Spanish);
    assert_eq!(reopened.profile(id).unwrap(), before);
}

#[test]
fn provider_status_parameters_survive_localization_and_ipc_serialization() {
    let error = Error::message("error.http_rate_delay")
        .with("status", 429)
        .with("seconds", 12);
    let wire = serde_json::to_value(&error).unwrap();
    assert_eq!(
        wire,
        json!({
            "key": "error.http_rate_delay",
            "args": { "status": "429", "seconds": "12" }
        })
    );
    let spanish = error.0.render(Language::Spanish);
    assert!(spanish.contains("429") && spanish.contains("12 s"));
    assert_ne!(error.to_string(), spanish);
    assert_eq!(
        Message::new("turn.waiting").to_string(),
        "Waiting for the model…"
    );
}

#[test]
fn draft_connection_test_enforces_route_bound_credentials() {
    let directory = tempfile::tempdir().unwrap();
    let vault = TestVault::default();
    let config = Config::open(
        directory.path().join("settings.json"),
        Box::new(vault.clone()),
    )
    .unwrap();

    // Unsaved draft with explicit key works without persisting anything.
    let mut unsaved = compatible("https://gateway.example/tenant/v1/");
    unsaved.name.clear();
    let (route, key) = config
        .test_draft_connection(unsaved, Some(Secret::new("draft-key".into())), false)
        .unwrap();
    assert_eq!(route.model, "fixture");
    assert_eq!(key.unwrap().as_str(), "draft-key");
    assert!(config.view().profiles.is_empty() && vault.0.lock().unwrap().is_empty());

    // Save a profile and verify same-route model change reuses the stored key.
    let view = config
        .save_profile(
            compatible("https://gateway.example/tenant/v1"),
            Some(Secret::new("saved-key".into())),
            false,
            false,
        )
        .unwrap();
    let mut draft = config.profile(&view.selected_profile).unwrap();
    draft.model = "new-model".into();
    let (route, key) = config
        .test_draft_connection(draft.clone(), None, false)
        .unwrap();
    assert_eq!(route.model, "new-model");
    assert_eq!(key.unwrap().as_str(), "saved-key");

    // Clearing key or changing endpoint/header/provider must NOT reuse stored key.
    assert_eq!(
        config
            .test_draft_connection(draft.clone(), None, true)
            .err()
            .unwrap()
            .0
            .key,
        "error.key_required"
    );
    let mut moved = draft.clone();
    moved.base_url = "https://gateway.example/other-tenant/v1".into();
    assert_eq!(
        config
            .test_draft_connection(moved, None, false)
            .err()
            .unwrap()
            .0
            .key,
        "error.key_required"
    );
    let mut reheadered = draft.clone();
    reheadered.key_header = "x-other-key".into();
    assert_eq!(
        config
            .test_draft_connection(reheadered, None, false)
            .err()
            .unwrap()
            .0
            .key,
        "error.key_required"
    );
    let mut insecure = compatible("http://gateway.example/v1");
    insecure.model = "fixture".into();
    assert_eq!(
        config
            .test_draft_connection(insecure, Some(Secret::new("k".into())), false)
            .err()
            .unwrap()
            .0
            .key,
        "error.api_base_https"
    );
}

#[test]
fn skill_delete_and_reference_removal_are_symlink_safe_and_clean_state() {
    let root = tempfile::tempdir().unwrap();
    let skills = Skills::new(root.path().join("skills"));
    let config = Config::open(
        root.path().join("settings.json"),
        Box::new(TestVault::default()),
    )
    .unwrap();

    // Verify quoted YAML descriptions containing colons and custom frontmatter round-trip cleanly.
    let markdown = "---\nname: api-audit\ndescription: \"Use for: HTTP 401/403 & release notes\"\nallowed-tools: shell\n---\n\nCheck auth headers.\n";
    let saved = skills.save(markdown, None, true).unwrap();
    assert_eq!(saved.description, "Use for: HTTP 401/403 & release notes");

    let ref_a = root.path().join("alpha.md");
    let ref_b = root.path().join("beta.md");
    fs::write(&ref_a, "# Alpha").unwrap();
    fs::write(&ref_b, "# Beta").unwrap();
    skills.add_reference("api-audit", &ref_a).unwrap();
    skills.add_reference("api-audit", &ref_b).unwrap();

    // Remove one reference; invalid traversal names must fail.
    assert!(skills.remove_reference("api-audit", "../SKILL.md").is_err());
    assert!(skills.remove_reference("api-audit", ".hidden.md").is_err());
    skills.remove_reference("api-audit", "alpha.md").unwrap();
    let after = skills.read("api-audit", true).unwrap();
    assert_eq!(after.summary.references, vec!["beta.md"]);

    // Disable, delete, clean config state, and recreate -> must start enabled.
    let export_dir = root.path().join("exports");
    fs::create_dir(&export_dir).unwrap();
    skills.export("api-audit", &export_dir).unwrap();
    assert_eq!(
        fs::read_to_string(export_dir.join("api-audit/SKILL.md")).unwrap(),
        markdown
    );
    assert_eq!(
        fs::read_to_string(export_dir.join("api-audit/references/beta.md")).unwrap(),
        "# Beta"
    );
    assert!(skills.export("api-audit", &export_dir).is_err());

    // Windows reserved device names and NTFS-illegal reference chars are rejected portably.
    let reserved_skill = "---\nname: con\ndescription: Invalid on Windows.\n---\n\nBody.\n";
    assert!(skills.save(reserved_skill, None, true).is_err());
    let reserved_ref = root.path().join("nul.md");
    fs::write(&reserved_ref, "# Invalid").unwrap();
    assert!(skills.add_reference("api-audit", &reserved_ref).is_err());

    config.set_skill_enabled("api-audit", false).unwrap();
    assert!(!config.skill_enabled("api-audit"));
    skills.delete("api-audit").unwrap();
    config.remove_skill_state("api-audit").unwrap();
    assert!(!skills.exists("api-audit"));
    assert!(config.skill_enabled("api-audit"));
    assert!(skills.delete("../outside").is_err());

    #[cfg(unix)]
    {
        let outside = root.path().join("outside-dir");
        fs::create_dir(&outside).unwrap();
        let secret_file = outside.join("SKILL.md");
        fs::write(&secret_file, markdown).unwrap();
        std::os::unix::fs::symlink(&outside, root.path().join("skills").join("linked-skill"))
            .unwrap();
        assert!(skills.delete("linked-skill").is_err());
        assert!(secret_file.exists());
    }
}

#[test]
fn clipboard_image_uri_and_file_validation_reject_non_images_and_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let image = attachments::from_rgba(2, 2, vec![255; 16]).unwrap();
    let (png_bytes, _) = image.image_data().unwrap();
    let img_path = root.path().join("my shot.png");
    fs::write(&img_path, png_bytes).unwrap();
    let txt_path = root.path().join("note.txt");
    fs::write(&txt_path, "not an image").unwrap();

    let uri = url::Url::from_file_path(&img_path).unwrap().to_string();
    let parsed = attachments::file_uri_to_path(&uri).unwrap();
    assert_eq!(parsed, img_path);
    assert!(attachments::is_image_path(&parsed));
    assert!(!attachments::is_image_path(&txt_path));
    assert!(attachments::file_uri_to_path("https://example.com/a.png").is_none());

    let loaded = attachments::from_image_file(&parsed).unwrap();
    assert_eq!(loaded.name, "my shot.png");
    assert!(attachments::from_image_file(&txt_path).is_err());

    #[cfg(unix)]
    {
        let link = root.path().join("linked.png");
        std::os::unix::fs::symlink(&img_path, &link).unwrap();
        assert!(attachments::from_image_file(&link).is_err());
    }
}

#[test]
fn update_settings_remain_compatible_with_v1_settings_files() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "version": 1,
            "language": "en",
            "profiles": [],
            "selected_profile": "",
            "shortcut": "Ctrl+Alt+Space",
            "disabled_skills": []
        }))
        .unwrap(),
    )
    .unwrap();

    let config = Config::open(path.clone(), Box::new(TestVault::default())).unwrap();
    let initial = config.view();
    assert!(initial.updates.auto_check);
    assert_eq!(initial.updates.skipped_version, None);
    assert_eq!(initial.updates.last_checked_at, None);

    let after_toggle = config.set_auto_update_check(false).unwrap();
    assert!(!after_toggle.updates.auto_check);

    let after_skip = config
        .set_skipped_version(Some("v0.1.2".to_owned()))
        .unwrap();
    assert_eq!(after_skip.updates.skipped_version.as_deref(), Some("0.1.2"));

    config.record_update_check(1_700_000_000).unwrap();

    let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["version"], json!(1));

    let reloaded = Config::open(path, Box::new(TestVault::default())).unwrap();
    let view = reloaded.view();
    assert!(!view.updates.auto_check);
    assert_eq!(view.updates.skipped_version.as_deref(), Some("0.1.2"));
    assert_eq!(view.updates.last_checked_at, Some(1_700_000_000));
}

#[test]
fn follow_ups_and_appearance_default_off_and_system_for_older_settings_files() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "version": 1,
            "language": "es",
            "profiles": [],
            "selected_profile": "",
            "shortcut": "Ctrl+Alt+Space",
            "disabled_skills": [],
            "audio": {"dictation_shortcut": "primary_shift_v"}
        }))
        .unwrap(),
    )
    .unwrap();

    let config = Config::open(path.clone(), Box::new(TestVault::default())).unwrap();
    let initial = config.view();
    assert!(!initial.follow_ups);
    assert!(!config.follow_ups());
    assert!(!initial.always_on_top);
    assert!(!config.always_on_top());
    assert!(
        initial.hide_on_blur,
        "older files keep hiding on focus loss"
    );
    assert_eq!(initial.appearance, Appearance::System);
    let wire = serde_json::to_value(&initial).unwrap();
    assert_eq!(wire["follow_ups"], json!(false));
    assert_eq!(wire["always_on_top"], json!(false));
    assert_eq!(wire["hide_on_blur"], json!(true));
    assert_eq!(wire["appearance"], json!("system"));
    assert_eq!(
        wire["audio"]["dictation_shortcut"],
        json!("primary_shift_v")
    );

    assert!(config.set_follow_ups(true).unwrap().follow_ups);
    assert!(config.set_always_on_top(true).unwrap().always_on_top);
    assert!(config.always_on_top());
    assert!(!config.set_hide_on_blur(false).unwrap().hide_on_blur);
    assert_eq!(
        config.set_appearance(Appearance::Dark).unwrap().appearance,
        Appearance::Dark
    );
    let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["follow_ups"], json!(true));
    assert_eq!(raw["always_on_top"], json!(true));
    assert_eq!(raw["hide_on_blur"], json!(false));
    assert_eq!(raw["appearance"], json!("dark"));

    let reloaded = Config::open(path, Box::new(TestVault::default())).unwrap();
    let view = reloaded.view();
    assert!(view.follow_ups);
    assert!(view.always_on_top);
    assert!(reloaded.always_on_top());
    assert!(!view.hide_on_blur);
    assert_eq!(view.appearance, Appearance::Dark);
    assert_eq!(view.language, Language::Spanish);
    assert_eq!(
        serde_json::from_value::<Appearance>(json!("light")).unwrap(),
        Appearance::Light
    );
}

fn open_with_shortcut(fields: Value) -> (tempfile::TempDir, std::path::PathBuf, Config) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    let mut settings =
        json!({"version": 1, "language": "en", "profiles": [], "selected_profile": ""});
    settings
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    fs::write(&path, serde_json::to_vec(&settings).unwrap()).unwrap();
    let config = Config::open(path.clone(), Box::new(TestVault::default())).unwrap();
    (root, path, config)
}

#[test]
fn global_shortcut_defaults_to_ctrl_shift_space() {
    assert_eq!(DEFAULT_SHORTCUT, "Ctrl+Shift+Space");
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.json");
    let config = Config::open(path.clone(), Box::new(TestVault::default())).unwrap();
    assert_eq!(config.view().shortcut, "Ctrl+Shift+Space");

    config.set_follow_ups(true).unwrap();
    let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["shortcut"], json!("Ctrl+Shift+Space"));
    assert_eq!(raw["shortcut_revision"], json!(1));

    let (_root, _, missing) = open_with_shortcut(json!({}));
    assert_eq!(missing.view().shortcut, "Ctrl+Shift+Space");
    assert_eq!(missing.view().call_shortcut, "Ctrl+Alt+Space");
    let (_root, _, blank) = open_with_shortcut(json!({"shortcut": "  ", "shortcut_revision": 1}));
    assert_eq!(blank.view().shortcut, "Ctrl+Shift+Space");
}

#[test]
fn disabling_the_call_shortcut_preserves_the_text_shortcut_after_restart() {
    let (_root, path, config) = open_with_shortcut(json!({}));
    config
        .set_shortcuts(config.view().shortcut, Some(String::new()))
        .unwrap();
    let reloaded = Config::open(path, Box::new(TestVault::default())).unwrap();
    assert!(reloaded.view().call_shortcut.is_empty());
    assert_eq!(reloaded.view().shortcut, "Ctrl+Shift+Space");
}

#[test]
fn saved_legacy_default_shortcut_moves_to_ctrl_shift_space_once() {
    let (_root, path, config) = open_with_shortcut(json!({"shortcut": "Ctrl+Alt+Space"}));
    assert_eq!(config.view().shortcut, "Ctrl+Shift+Space");

    // A shortcut chosen after the move is kept, even the old default.
    config.set_shortcut("Ctrl+Alt+Space".to_owned()).unwrap();
    let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["shortcut"], json!("Ctrl+Alt+Space"));
    assert_eq!(raw["shortcut_revision"], json!(1));
    let reloaded = Config::open(path, Box::new(TestVault::default())).unwrap();
    assert_eq!(reloaded.view().shortcut, "Ctrl+Alt+Space");

    let (_root, _, custom) = open_with_shortcut(json!({"shortcut": "Super+K"}));
    assert_eq!(custom.view().shortcut, "Super+K");
}
