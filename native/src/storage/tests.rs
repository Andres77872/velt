use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
use velt_core::{
    audio::{DictationMode, DictationShortcut},
    config::{Appearance, TextSize},
    update::{CHECK_INTERVAL_SECS, is_check_due},
};

// Exercise the settings used by both installed profiles. No global environment
// changes and no personal settings or credential lookups are needed here.
#[test]
fn voice_and_display_preferences_survive_restart_without_overwriting_standard() -> Result<()> {
    let home = tempfile::tempdir()?;
    let data = tempfile::tempdir()?;
    let source = home.path().join(ORIGINAL).join("settings.json");
    let standard = Config::open(source.clone(), Box::new(NativeVault))?;
    standard.set_language(Language::Spanish)?;
    standard.set_appearance(Appearance::Dark)?;
    let mut voice = standard.audio_settings();
    voice.dictation_shortcut = DictationShortcut::F8;
    standard.save_audio_settings(voice.clone())?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    standard.record_update_check(now)?;
    standard.set_skipped_version(Some(env!("CARGO_PKG_VERSION").into()))?;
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

// The primary installation opens the live profile in place. This reproduces
// the standard config/data layout and the single-directory portable layout.
#[test]
fn native_upgrade_keeps_installed_and_portable_preferences_separate() -> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path().join("config").join(ORIGINAL);
    let data = root.path().join("data").join(ORIGINAL);
    let path = home.join("settings.json");
    let installed = Config::open(path.clone(), Box::new(NativeVault))?;
    installed.set_language(Language::Spanish)?;
    installed.set_shortcuts("Ctrl+Shift+Space".into(), Some(String::new()))?;
    installed.record_update_check(1234)?;
    installed.set_skipped_version(Some(env!("CARGO_PKG_VERSION").into()))?;
    let expected = fs::read(&path)?;
    let starter = Language::Spanish.text("skill.starter");
    let skill = Skills::new(data.join("skills")).save(starter, None, true)?;
    let native = Storage::open_standard(&home, &data)?;
    assert_eq!(native.config.language(), Language::Spanish);
    assert_eq!(native.config.view().shortcut, "Ctrl+Shift+Space");
    assert_eq!(native.config.view().call_shortcut, "");
    assert_eq!(native.skills.read(&skill.name, true)?.markdown, starter);
    let dir = crate::portable::prepare_data_dir(root.path()).map_err(anyhow::Error::msg)?;
    let portable = Storage::open(Some(&dir))?;
    portable.config.set_language(Language::English)?;
    assert!(dir.join("settings.json").is_file());
    assert!(!portable.skills.exists(&skill.name));
    assert_eq!(
        Storage::open(Some(&dir))?.config.language(),
        Language::English
    );
    assert_eq!(fs::read(path)?, expected);
    Ok(())
}
