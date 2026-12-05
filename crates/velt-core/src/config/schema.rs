use super::{
    DEFAULT_SHORTCUT,
    profile::{Profile, SearchProvider},
};
use crate::{audio::AudioSettings, locale::Language, update::UpdateSettings};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Settings {
    pub(super) version: u32,
    #[serde(default)]
    pub(super) language: Language,
    #[serde(default)]
    pub(super) profiles: Vec<Profile>,
    #[serde(default)]
    pub(super) selected_profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) brave_credential: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) search_credentials: BTreeMap<SearchProvider, String>,
    #[serde(default = "default_shortcut")]
    pub(super) shortcut: String,
    #[serde(default)]
    pub(super) disabled_skills: Vec<String>,
    #[serde(default)]
    pub(super) updates: UpdateSettings,
    #[serde(default)]
    pub(super) audio: AudioSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fish_audio_credential: Option<String>,
}

fn default_shortcut() -> String {
    DEFAULT_SHORTCUT.to_owned()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            language: Language::default(),
            profiles: vec![],
            selected_profile: String::new(),
            brave_credential: None,
            search_credentials: BTreeMap::new(),
            shortcut: default_shortcut(),
            disabled_skills: vec![],
            updates: UpdateSettings::default(),
            audio: AudioSettings::default(),
            fish_audio_credential: None,
        }
    }
}

#[derive(Serialize)]
pub struct ProfileView {
    #[serde(flatten)]
    pub profile: Profile,
    pub key_state: &'static str,
}

#[derive(Serialize)]
pub struct SettingsView {
    pub language: Language,
    pub profiles: Vec<ProfileView>,
    pub selected_profile: String,
    pub search_key_states: BTreeMap<SearchProvider, &'static str>,
    pub shortcut: String,
    pub disabled_skills: Vec<String>,
    pub updates: UpdateSettings,
    pub audio: AudioSettings,
    pub fish_audio_key_state: &'static str,
}
