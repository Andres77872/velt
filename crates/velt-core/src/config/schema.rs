use super::{
    DEFAULT_SHORTCUT, SHORTCUT_REVISION,
    profile::{Profile, SearchProvider},
};
use crate::{
    audio::{AudioSettings, CallEngine},
    locale::Language,
    update::UpdateSettings,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Color scheme of the panel. `System` follows the desktop's light or dark preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextSize {
    #[default]
    Standard,
    Large,
    Larger,
}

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
    #[serde(default = "default_call_shortcut")]
    pub(super) call_shortcut: String,
    /// Which [`DEFAULT_SHORTCUT`] `shortcut` was last reconciled with. Files written before the
    /// field existed read as 0.
    #[serde(default)]
    pub(super) shortcut_revision: u32,
    #[serde(default)]
    pub(super) disabled_skills: Vec<String>,
    #[serde(default)]
    pub(super) updates: UpdateSettings,
    #[serde(default)]
    pub(super) audio: AudioSettings,
    // Older Velt versions reject unknown nested audio fields, but tolerate
    // additional top-level settings. Keep the engine here on disk.
    #[serde(default, skip_serializing_if = "CallEngine::is_cascade")]
    pub(super) call_engine: CallEngine,
    /// Keep the last shortcut in audio. Velt 0.1.9 rejects new fields and enum
    /// values there, but accepts optional preferences at the top level.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) dictation_button_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fish_audio_credential: Option<String>,
    /// Opt-in: one extra short request after each answer to suggest follow-up questions.
    #[serde(default)]
    pub(super) follow_ups: bool,
    /// Keep the window above other windows and skip auto-hiding when focus moves away.
    #[serde(default)]
    pub(super) always_on_top: bool,
    /// Hide the window when focus moves to another app and it holds nothing typed or in progress.
    #[serde(default = "default_hide_on_blur")]
    pub(super) hide_on_blur: bool,
    #[serde(default)]
    pub(super) appearance: Appearance,
    #[serde(default)]
    pub(super) text_size: TextSize,
    #[serde(default)]
    pub(super) hold_answer_start: bool,
    #[serde(default)]
    pub(super) notify_when_hidden: bool,
}

fn default_shortcut() -> String {
    DEFAULT_SHORTCUT.to_owned()
}

fn default_call_shortcut() -> String {
    super::DEFAULT_CALL_SHORTCUT.to_owned()
}

fn default_hide_on_blur() -> bool {
    true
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
            call_shortcut: default_call_shortcut(),
            shortcut_revision: SHORTCUT_REVISION,
            disabled_skills: vec![],
            updates: UpdateSettings::default(),
            audio: AudioSettings::default(),
            call_engine: CallEngine::default(),
            dictation_button_only: false,
            fish_audio_credential: None,
            follow_ups: false,
            always_on_top: false,
            hide_on_blur: default_hide_on_blur(),
            appearance: Appearance::default(),
            text_size: TextSize::default(),
            hold_answer_start: false,
            notify_when_hidden: false,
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
    pub call_shortcut: String,
    pub disabled_skills: Vec<String>,
    pub updates: UpdateSettings,
    pub audio: AudioSettings,
    pub fish_audio_key_state: &'static str,
    pub follow_ups: bool,
    pub always_on_top: bool,
    pub hide_on_blur: bool,
    pub appearance: Appearance,
    pub text_size: TextSize,
    pub hold_answer_start: bool,
    pub notify_when_hidden: bool,
}
