use super::{
    DEFAULT_SHORTCUT, FISH_AUDIO_SLOT, LEGACY_DEFAULT_SHORTCUT, SHORTCUT_REVISION, Secret, Vault,
    profile::{Auth, SearchProvider},
    schema::{Appearance, ProfileView, Settings, SettingsView, TextSize},
};
use crate::{
    Error, Result,
    audio::{AudioSettings, DictationShortcut},
    locale::Language,
    update::UpdateSettings,
    util::atomic_write,
};
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::PathBuf,
    sync::Mutex,
};
use uuid::Uuid;

pub(super) struct Stored {
    pub(super) settings: Settings,
    pub(super) session_keys: HashMap<String, Secret>,
}

pub struct Config {
    path: PathBuf,
    pub(super) vault: Box<dyn Vault>,
    pub(super) stored: Mutex<Stored>,
}

impl Settings {
    fn effective_audio(&self) -> AudioSettings {
        let mut audio = self.audio.clone();
        audio.call_engine = self.call_engine;
        if self.dictation_button_only {
            audio.dictation_shortcut = DictationShortcut::Disabled;
        }
        audio
    }
}

fn bound_reference(reference: &str, binding: &str) -> bool {
    reference
        .split_once('_')
        .is_some_and(|(id, recorded)| Uuid::parse_str(id).is_ok() && recorded == binding)
}

/// Moves a shortcut still on an earlier default to [`DEFAULT_SHORTCUT`], once, and replaces a blank
/// one. The change is kept in memory and saved with the next settings write.
fn normalize_shortcut(settings: &mut Settings) {
    if settings.shortcut_revision < SHORTCUT_REVISION {
        if settings.shortcut.trim() == LEGACY_DEFAULT_SHORTCUT {
            DEFAULT_SHORTCUT.clone_into(&mut settings.shortcut);
        }
        settings.shortcut_revision = SHORTCUT_REVISION;
    }
    if settings.shortcut.trim().is_empty() {
        DEFAULT_SHORTCUT.clone_into(&mut settings.shortcut);
    }
}

pub(super) fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 8192 || key.contains(char::is_whitespace) {
        return Err(Error::message("error.api_key"));
    }
    Ok(())
}

impl Config {
    pub fn open(path: PathBuf, vault: Box<dyn Vault>) -> Result<Self> {
        Self::open_with_language(path, vault, Language::default())
    }

    /// Use the desktop preference only when creating a new configuration.
    pub fn open_with_language(
        path: PathBuf,
        vault: Box<dyn Vault>,
        language: Language,
    ) -> Result<Self> {
        let settings = match File::open(&path) {
            Ok(file) => {
                let mut bytes = vec![];
                file.take(512 * 1024 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| Error::message("error.settings_read"))?;
                if bytes.len() > 512 * 1024 {
                    return Err(Error::message("error.settings_size"));
                }
                let mut settings: Settings = serde_json::from_slice(&bytes)
                    .map_err(|_| Error::message("error.settings_invalid"))?;
                if settings.version != 1 {
                    return Err(Error::message("error.settings_version"));
                }
                for profile in &mut settings.profiles {
                    profile.normalize()?;
                    if profile.auth == Auth::None
                        || profile
                            .credential
                            .as_ref()
                            .is_some_and(|id| !bound_reference(id, &profile.credential_binding()))
                    {
                        profile.credential = None;
                    }
                }
                settings
                    .search_credentials
                    .retain(|provider, id| bound_reference(id, provider.credential_slot()));
                if let Some(legacy) = settings.brave_credential.take()
                    && bound_reference(&legacy, SearchProvider::Brave.credential_slot())
                {
                    settings
                        .search_credentials
                        .entry(SearchProvider::Brave)
                        .or_insert(legacy);
                }
                if settings
                    .fish_audio_credential
                    .as_ref()
                    .is_some_and(|id| !bound_reference(id, FISH_AUDIO_SLOT))
                {
                    settings.fish_audio_credential = None;
                }
                let _ = settings.audio.normalize();
                if settings.audio.dictation_shortcut == DictationShortcut::Disabled {
                    settings.dictation_button_only = true;
                    settings.audio.dictation_shortcut = DictationShortcut::default();
                }
                normalize_shortcut(&mut settings);
                settings
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings {
                language,
                // Leave paste-as-plain-text available. Existing files keep their saved
                // shortcut, including the legacy default when the audio field was absent.
                dictation_button_only: true,
                ..Settings::default()
            },
            Err(_) => return Err(Error::message("error.settings_open")),
        };
        Ok(Self {
            path,
            vault,
            stored: Mutex::new(Stored {
                settings,
                session_keys: HashMap::new(),
            }),
        })
    }

    fn write(&self, settings: &Settings) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(settings)
            .map_err(|_| Error::message("error.settings_prepare"))?;
        atomic_write(&self.path, &bytes)
    }

    pub fn view(&self) -> SettingsView {
        let stored = self.stored.lock().unwrap();
        let key_state =
            |id: &str, reference: bool| match (stored.session_keys.contains_key(id), reference) {
                (true, _) => "session",
                (_, true) => "saved",
                _ => "missing",
            };
        SettingsView {
            language: stored.settings.language,
            profiles: stored
                .settings
                .profiles
                .iter()
                .map(|profile| {
                    let mut safe = profile.clone();
                    let saved = safe.credential.take().is_some();
                    ProfileView {
                        profile: safe,
                        key_state: key_state(&profile.id, saved),
                    }
                })
                .collect(),
            selected_profile: stored.settings.selected_profile.clone(),
            search_key_states: SearchProvider::ALL
                .into_iter()
                .map(|provider| {
                    (
                        provider,
                        key_state(
                            provider.credential_slot(),
                            stored.settings.search_credentials.contains_key(&provider),
                        ),
                    )
                })
                .collect(),
            shortcut: stored.settings.shortcut.clone(),
            call_shortcut: stored.settings.call_shortcut.clone(),
            disabled_skills: stored.settings.disabled_skills.clone(),
            updates: stored.settings.updates.clone(),
            audio: stored.settings.effective_audio(),
            fish_audio_key_state: key_state(
                FISH_AUDIO_SLOT,
                stored.settings.fish_audio_credential.is_some(),
            ),
            follow_ups: stored.settings.follow_ups,
            always_on_top: stored.settings.always_on_top,
            hide_on_blur: stored.settings.hide_on_blur,
            appearance: stored.settings.appearance,
            text_size: stored.settings.text_size,
            notify_when_hidden: stored.settings.notify_when_hidden,
            hold_answer_start: stored.settings.hold_answer_start,
        }
    }

    pub fn set_shortcut(&self, shortcut: String) -> Result<()> {
        self.set_shortcuts(shortcut, None)
    }

    pub fn set_shortcuts(&self, shortcut: String, call_shortcut: Option<String>) -> Result<()> {
        self.update(|next| {
            next.shortcut = shortcut;
            if let Some(call) = call_shortcut {
                next.call_shortcut = call;
            }
            Ok(())
        })
    }

    pub fn language(&self) -> Language {
        self.stored.lock().unwrap().settings.language
    }

    pub fn set_language(&self, language: Language) -> Result<SettingsView> {
        self.update(|next| {
            next.language = language;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn update_settings(&self) -> UpdateSettings {
        self.stored.lock().unwrap().settings.updates.clone()
    }

    pub fn set_auto_update_check(&self, enabled: bool) -> Result<SettingsView> {
        self.update(|next| {
            next.updates.auto_check = enabled;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn follow_ups(&self) -> bool {
        self.stored.lock().unwrap().settings.follow_ups
    }

    pub fn set_follow_ups(&self, enabled: bool) -> Result<SettingsView> {
        self.update(|next| {
            next.follow_ups = enabled;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn notify_when_hidden(&self) -> bool {
        self.stored.lock().unwrap().settings.notify_when_hidden
    }

    pub fn set_notify_when_hidden(&self, enabled: bool) -> Result<SettingsView> {
        self.update(|next| {
            next.notify_when_hidden = enabled;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn set_hold_answer_start(&self, enabled: bool) -> Result<SettingsView> {
        self.update(|next| {
            next.hold_answer_start = enabled;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn always_on_top(&self) -> bool {
        self.stored.lock().unwrap().settings.always_on_top
    }

    pub fn set_always_on_top(&self, enabled: bool) -> Result<SettingsView> {
        self.update(|next| {
            next.always_on_top = enabled;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn set_hide_on_blur(&self, enabled: bool) -> Result<SettingsView> {
        self.update(|next| {
            next.hide_on_blur = enabled;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn set_appearance(&self, appearance: Appearance) -> Result<SettingsView> {
        self.update(|next| {
            next.appearance = appearance;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn set_text_size(&self, size: TextSize) -> Result<SettingsView> {
        self.update(|next| {
            next.text_size = size;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn set_skipped_version(&self, version: Option<String>) -> Result<SettingsView> {
        let normalized = version
            .as_deref()
            .and_then(crate::update::normalize_version);
        self.update(|next| {
            next.updates.skipped_version = normalized;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn record_update_check(&self, epoch_secs: u64) -> Result<()> {
        self.update(|next| {
            next.updates.last_checked_at = Some(epoch_secs);
            Ok(())
        })
    }

    pub fn audio_settings(&self) -> AudioSettings {
        self.stored.lock().unwrap().settings.effective_audio()
    }

    pub fn save_audio_settings(&self, mut audio: AudioSettings) -> Result<SettingsView> {
        audio.normalize()?;
        self.update(|next| {
            next.dictation_button_only = audio.dictation_shortcut == DictationShortcut::Disabled;
            if next.dictation_button_only {
                audio.dictation_shortcut = next.audio.dictation_shortcut;
            }
            next.call_engine = std::mem::take(&mut audio.call_engine);
            next.audio = audio;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn skill_enabled(&self, id: &str) -> bool {
        !self
            .stored
            .lock()
            .unwrap()
            .settings
            .disabled_skills
            .iter()
            .any(|item| item == id)
    }

    pub fn set_skill_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        self.update(|next| {
            next.disabled_skills.retain(|item| item != id);
            if !enabled {
                next.disabled_skills.push(id.to_owned());
            }
            Ok(())
        })
    }

    pub fn remove_skill_state(&self, id: &str) -> Result<()> {
        let needs_update = self
            .stored
            .lock()
            .unwrap()
            .settings
            .disabled_skills
            .iter()
            .any(|item| item == id);
        if !needs_update {
            return Ok(());
        }
        self.update(|next| {
            next.disabled_skills.retain(|item| item != id);
            Ok(())
        })
    }

    pub(super) fn update(&self, change: impl FnOnce(&mut Settings) -> Result<()>) -> Result<()> {
        let mut stored = self.stored.lock().unwrap();
        let mut next = stored.settings.clone();
        change(&mut next)?;
        self.commit(&mut stored, next, None)
    }

    pub(super) fn key(
        &self,
        stored: &Stored,
        id: &str,
        reference: Option<&str>,
    ) -> Result<Secret> {
        if let Some(key) = stored.session_keys.get(id) {
            return Ok(key.clone());
        }
        let reference = reference.ok_or_else(|| Error::message("error.key_required"))?;
        self.vault.get(reference)
    }

    pub(super) fn stage_key(
        &self,
        key: Option<&str>,
        session_only: bool,
        binding: &str,
    ) -> Result<Option<String>> {
        let Some(key) = key else { return Ok(None) };
        validate_key(key)?;
        if session_only {
            return Ok(None);
        }
        let id = format!("{}_{binding}", Uuid::new_v4());
        self.vault.put(&id, key)?;
        Ok(Some(id))
    }

    pub(super) fn commit(
        &self,
        stored: &mut Stored,
        next: Settings,
        staged: Option<&str>,
    ) -> Result<()> {
        if let Err(e) = self.write(&next) {
            if let Some(id) = staged {
                self.vault.remove(id);
            }
            return Err(e);
        }
        stored.settings = next;
        Ok(())
    }
}
