use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
use velt_core::{
    audio::{DictationMode, DictationShortcut},
    config::{Appearance, TextSize},
    update::{CHECK_INTERVAL_SECS, is_check_due},
};

// Exercise the settings used by both real desktop hosts. No global environment
// changes and no personal settings or credential lookups are needed here.
#[test]
fn voice_and_display_preferences_survive_restart_without_overwriting_tauri() -> Result<()> {
    let home = tempfile::tempdir()?;
    let data = tempfile::tempdir()?;
    let source = home.path().join(ORIGINAL).join("settings.json");
    let tauri = Config::open(source.clone(), Box::new(NativeVault))?;
    tauri.set_language(Language::Spanish)?;
    tauri.set_appearance(Appearance::Dark)?;
    let mut voice = tauri.audio_settings();
    voice.dictation_shortcut = DictationShortcut::F8;
    tauri.save_audio_settings(voice.clone())?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    tauri.record_update_check(now)?;
    tauri.set_skipped_version(Some(env!("CARGO_PKG_VERSION").into()))?;
    let before = fs::read(&source)?;

    let native = Storage::open_in(home.path(), data.path())?;
    let settings = native.config.view();
    assert_eq!(settings.language, Language::Spanish);
    assert_eq!(settings.appearance, Appearance::Dark);
    assert_eq!(settings.audio, voice);
    assert_eq!(settings.shortcut, DEFAULT_QUICK);
    assert_eq!(settings.call_shortcut, DEFAULT_CALL);
    assert!(settings.updates.skipped_version.is_none());
    assert!(is_check_due(
        settings.updates.last_checked_at,
        now,
        CHECK_INTERVAL_SECS
    ));

    voice.dictation_mode = DictationMode::PushToTalk;
    native.config.save_audio_settings(voice.clone())?;
    native.config.set_appearance(Appearance::Light)?;
    native.config.set_text_size(TextSize::Large)?;
    native.config.set_auto_update_check(false)?;
    drop(native);

    let saved = Storage::open_in(home.path(), data.path())?.config.view();
    assert_eq!(saved.appearance, Appearance::Light);
    assert_eq!(saved.text_size, TextSize::Large);
    assert_eq!(saved.audio, voice);
    assert!(!saved.updates.auto_check);
    assert_eq!(fs::read(source)?, before);
    Ok(())
}

#[test]
fn removing_an_imported_skill_or_changing_a_command_is_local() -> Result<()> {
    let home = tempfile::tempdir()?;
    let data = tempfile::tempdir()?;
    let source = data.path().join(ORIGINAL);
    let skills = Skills::new(source.join("skills"));
    // The built-in starter and first enabled command are the same controls
    // offered by Settings → Skills and Settings → Commands.
    let starter = Language::English.text("skill.starter");
    let skill = skills.save(starter, None, true)?;
    let path = home.path().join(ORIGINAL).join("commands.json");
    let commands = Commands::open(path.clone())?;
    let usage_path = source.join("command_usage.json");
    let usage = CommandUsageStore::open(usage_path.clone());
    let id = commands
        .list(Language::English, &usage)
        .into_iter()
        .find(|c| c.enabled)
        .unwrap()
        .id;
    usage.record_use(&id);
    commands.toggle(&id, false)?;
    let original = commands.get(&id, Language::English, &usage).unwrap();

    let native = Storage::open_in(home.path(), data.path())?;
    assert_eq!(native.skills.read(&skill.name, true)?.markdown, starter);
    assert_eq!(
        native
            .commands
            .get(&id, Language::English, &native.usage)
            .unwrap(),
        original
    );
    native.skills.delete(&skill.name)?;
    native.commands.toggle(&id, true)?;
    native.usage.record_use(&id);
    drop(native);

    let saved = Storage::open_in(home.path(), data.path())?;
    let edited = saved
        .commands
        .get(&id, Language::English, &saved.usage)
        .unwrap();
    assert!(!saved.skills.exists(&skill.name));
    assert!(edited.enabled);
    assert_eq!(edited.use_count, original.use_count + 1);
    assert_eq!(skills.read(&skill.name, true)?.markdown, starter);
    let actual =
        Commands::open(path)?.get(&id, Language::English, &CommandUsageStore::open(usage_path));
    assert_eq!(actual.unwrap(), original);
    Ok(())
}
