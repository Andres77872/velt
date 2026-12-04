use crate::{Error, Result, audio::AudioSettings, locale::Language, update::UpdateSettings};
use reqwest::header::HeaderName;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

pub type Secret = Zeroizing<String>;

pub trait Vault: Send + Sync + 'static {
    fn get(&self, id: &str) -> Result<Secret>;
    fn put(&self, id: &str, secret: &str) -> Result<()>;
    fn remove(&self, id: &str);
}

pub const DEFAULT_SHORTCUT: &str = "Ctrl+Alt+Space";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    OpenAi,
    Anthropic,
    OpenRouter,
    Compatible,
}

impl Provider {
    pub fn supports_hosted_search(self) -> bool {
        matches!(self, Self::OpenAi | Self::Anthropic)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchProvider {
    #[default]
    Brave,
    Serper,
    Exa,
    Tavily,
}

impl SearchProvider {
    pub const ALL: [Self; 4] = [Self::Brave, Self::Serper, Self::Exa, Self::Tavily];

    pub fn name(self) -> &'static str {
        match self {
            Self::Brave => "Brave Search",
            Self::Serper => "Serper.dev",
            Self::Exa => "Exa",
            Self::Tavily => "Tavily",
        }
    }

    fn credential_slot(self) -> &'static str {
        match self {
            Self::Brave => "brave-search",
            Self::Serper => "serper-search",
            Self::Exa => "exa-search",
            Self::Tavily => "tavily-search",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    Responses,
    Messages,
    ChatCompletions,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    #[default]
    Bearer,
    Header,
    None,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Capabilities {
    pub vision: bool,
    pub functions: bool,
    pub hosted_search: bool,
    pub vision_search: bool,
    pub vision_functions: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tools {
    pub web_search: bool,
    pub read_attachment: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_provider: Option<SearchProvider>,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            web_search: true,
            read_attachment: true,
            search_provider: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub provider: Provider,
    pub dialect: Dialect,
    pub model: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub key_header: String,
    #[serde(default)]
    pub workspace_id: String,
    #[serde(default = "enabled")]
    pub stream: bool,
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub tools: Tools,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credential: Option<String>,
}

const fn enabled() -> bool {
    true
}

impl Profile {
    pub fn endpoint(&self) -> Result<Url> {
        let operation: &[&str] = match self.dialect {
            Dialect::Responses => &["responses"],
            Dialect::Messages => &["messages"],
            Dialect::ChatCompletions => &["chat", "completions"],
        };
        self.operation_url(operation)
    }

    pub fn models_endpoint(&self) -> Result<Url> {
        self.operation_url(&["models"])
    }

    fn operation_url(&self, operation: &[&str]) -> Result<Url> {
        let mut url = self.base()?;
        url.path_segments_mut()
            .map_err(|_| Error::message("error.http_base"))?
            .pop_if_empty()
            .extend(operation);
        Ok(url)
    }

    fn base(&self) -> Result<Url> {
        let base = match self.provider {
            Provider::OpenAi => "https://api.openai.com/v1",
            Provider::Anthropic => "https://api.anthropic.com/v1",
            Provider::OpenRouter => "https://openrouter.ai/api/v1",
            Provider::Compatible => self.base_url.trim(),
        };
        let url = Url::parse(base).map_err(|_| Error::message("error.api_base"))?;
        if url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::message("error.api_base_parts"));
        }
        let loopback = match url.host() {
            Some(url::Host::Domain(domain)) => domain == "localhost",
            Some(url::Host::Ipv4(addr)) => addr.is_loopback(),
            Some(url::Host::Ipv6(addr)) => addr.is_loopback(),
            None => false,
        };
        if !(url.scheme() == "https"
            || (url.scheme() == "http" && (loopback || self.auth == Auth::None)))
        {
            return Err(Error::message("error.api_base_https"));
        }
        Ok(url)
    }

    pub fn normalize(&mut self) -> Result<()> {
        self.name = self.name.trim().to_owned();
        self.model = self.model.trim().to_owned();
        if self.name.is_empty()
            || self.name.len() > 96
            || self.model.is_empty()
            || self.model.len() > 256
        {
            return Err(Error::message("error.connection_required_fields"));
        }
        self.normalize_route()
    }

    fn normalize_route(&mut self) -> Result<()> {
        match self.provider {
            Provider::OpenAi => self.dialect = Dialect::Responses,
            Provider::Anthropic => self.dialect = Dialect::Messages,
            Provider::OpenRouter => self.dialect = Dialect::ChatCompletions,
            Provider::Compatible if self.dialect == Dialect::Messages => {
                return Err(Error::message("error.dialect"));
            }
            Provider::Compatible => {}
        }
        if self.provider != Provider::Compatible {
            self.auth = Auth::Bearer;
            self.stream = true;
        }
        if !self.provider.supports_hosted_search() {
            self.capabilities.hosted_search = false;
            self.capabilities.vision_search = false;
        }
        if self.provider != Provider::Anthropic {
            self.workspace_id.clear();
        }
        self.workspace_id = self.workspace_id.trim().to_owned();
        if self.workspace_id.len() > 128 || self.workspace_id.contains(char::is_whitespace) {
            return Err(Error::message("error.workspace"));
        }
        if self.auth == Auth::Header {
            let header = self.key_header.trim().to_ascii_lowercase();
            let reserved_prefix = ["content-", "proxy-", "sec-", "x-forwarded-"]
                .iter()
                .any(|prefix| header.starts_with(prefix));
            if reserved_prefix
                || header.len() > 64
                || HeaderName::from_bytes(header.as_bytes()).is_err()
                || matches!(
                    header.as_str(),
                    "accept"
                        | "accept-encoding"
                        | "authorization"
                        | "connection"
                        | "cookie"
                        | "expect"
                        | "host"
                        | "keep-alive"
                        | "origin"
                        | "referer"
                        | "te"
                        | "trailer"
                        | "transfer-encoding"
                        | "upgrade"
                        | "user-agent"
                        | "x-http-method-override"
                )
            {
                return Err(Error::message("error.key_header"));
            }
            self.key_header = header;
        } else {
            self.key_header.clear();
        }
        self.base_url = self.base()?.as_str().trim_end_matches('/').to_owned();
        Ok(())
    }

    fn binding(&self) -> (&str, Provider, Auth, &str, &str) {
        (
            &self.base_url,
            self.provider,
            self.auth,
            &self.key_header,
            &self.workspace_id,
        )
    }

    fn credential_binding(&self) -> String {
        let material =
            serde_json::to_vec(&(&self.id, self.binding())).expect("profile binding serializes");
        format!("{:x}", Sha256::digest(material))
    }

    pub fn same_route(&self, other: &Self) -> bool {
        self.id == other.id
            && self.binding() == other.binding()
            && self.dialect == other.dialect
            && self.model == other.model
            && self.stream == other.stream
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Settings {
    version: u32,
    #[serde(default)]
    language: Language,
    #[serde(default)]
    profiles: Vec<Profile>,
    #[serde(default)]
    selected_profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    brave_credential: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    search_credentials: BTreeMap<SearchProvider, String>,
    #[serde(default = "default_shortcut")]
    shortcut: String,
    #[serde(default)]
    disabled_skills: Vec<String>,
    #[serde(default)]
    updates: UpdateSettings,
    #[serde(default)]
    audio: AudioSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fish_audio_credential: Option<String>,
}

const FISH_AUDIO_SLOT: &str = "fish-audio";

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

struct Stored {
    settings: Settings,
    session_keys: HashMap<String, Secret>,
}

pub struct Config {
    path: PathBuf,
    vault: Box<dyn Vault>,
    stored: Mutex<Stored>,
}

fn bound_reference(reference: &str, binding: &str) -> bool {
    reference
        .split_once('_')
        .is_some_and(|(id, recorded)| Uuid::parse_str(id).is_ok() && recorded == binding)
}

fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 8192 || key.contains(char::is_whitespace) {
        return Err(Error::message("error.api_key"));
    }
    Ok(())
}

impl Config {
    pub fn open(path: PathBuf, vault: Box<dyn Vault>) -> Result<Self> {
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
                settings
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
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
            disabled_skills: stored.settings.disabled_skills.clone(),
            updates: stored.settings.updates.clone(),
            audio: stored.settings.audio.clone(),
            fish_audio_key_state: key_state(
                FISH_AUDIO_SLOT,
                stored.settings.fish_audio_credential.is_some(),
            ),
        }
    }

    pub fn profile(&self, id: &str) -> Result<Profile> {
        let stored = self.stored.lock().unwrap();
        stored
            .settings
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .cloned()
            .ok_or_else(|| Error::message("error.connection_required"))
    }

    pub fn save_profile(
        &self,
        mut profile: Profile,
        key: Option<Secret>,
        session_only: bool,
        clear_key: bool,
    ) -> Result<SettingsView> {
        profile.normalize()?;
        if profile.id.is_empty() {
            profile.id = Uuid::new_v4().to_string();
        }
        if Uuid::parse_str(&profile.id).is_err() {
            return Err(Error::message("error.connection_id"));
        }
        let mut stored = self.stored.lock().unwrap();
        let old = stored.settings.profiles.iter().find(|p| p.id == profile.id);
        if old.is_none() && stored.settings.profiles.len() >= 32 {
            return Err(Error::message("error.connection_limit"));
        }
        let old_ref = old.and_then(|p| p.credential.clone());
        let preserve = old.is_some_and(|p| p.binding() == profile.binding())
            && profile.auth != Auth::None
            && !clear_key
            && key.is_none();
        let valid_key = key.filter(|_| profile.auth != Auth::None && !clear_key);
        let staged = self.stage_key(
            valid_key.as_deref().map(String::as_str),
            session_only,
            &profile.credential_binding(),
        )?;
        profile.credential = if preserve {
            old_ref.clone()
        } else {
            staged.clone()
        };
        let mut next = stored.settings.clone();
        let id = profile.id.clone();
        if let Some(existing) = next.profiles.iter_mut().find(|p| p.id == id) {
            *existing = profile;
        } else {
            next.profiles.push(profile);
        }
        if next.selected_profile.is_empty() {
            next.selected_profile = id.clone();
        }
        self.commit(&mut stored, next, staged.as_deref())?;
        if !preserve {
            stored.session_keys.remove(&id);
            if let Some(key) = valid_key.filter(|_| session_only) {
                stored.session_keys.insert(id, key);
            }
            if let Some(old_ref) = old_ref {
                self.vault.remove(&old_ref);
            }
        }
        drop(stored);
        Ok(self.view())
    }

    pub fn select_profile(&self, id: &str) -> Result<()> {
        self.update(|next| {
            if !next.profiles.iter().any(|p| p.id == id) {
                return Err(Error::message("error.connection_existing"));
            }
            next.selected_profile = id.to_owned();
            Ok(())
        })
    }

    pub fn remove_profile(&self, id: &str) -> Result<SettingsView> {
        let mut stored = self.stored.lock().unwrap();
        let mut next = stored.settings.clone();
        if let Some(index) = next.profiles.iter().position(|p| p.id == id) {
            let profile = next.profiles.remove(index);
            if next.selected_profile == id {
                next.selected_profile = next
                    .profiles
                    .first()
                    .map_or(String::new(), |p| p.id.clone());
            }
            self.commit(&mut stored, next, None)?;
            stored.session_keys.remove(id);
            if let Some(reference) = profile.credential {
                self.vault.remove(&reference);
            }
        }
        drop(stored);
        Ok(self.view())
    }

    pub fn save_search_key(
        &self,
        provider: SearchProvider,
        key: Option<Secret>,
        session_only: bool,
    ) -> Result<SettingsView> {
        let mut stored = self.stored.lock().unwrap();
        let slot = provider.credential_slot();
        let staged = self.stage_key(key.as_deref().map(String::as_str), session_only, slot)?;
        let mut next = stored.settings.clone();
        let old = match &staged {
            Some(reference) => next.search_credentials.insert(provider, reference.clone()),
            None => next.search_credentials.remove(&provider),
        };
        self.commit(&mut stored, next, staged.as_deref())?;
        stored.session_keys.remove(slot);
        if let Some(key) = key.filter(|_| session_only) {
            stored.session_keys.insert(slot.to_owned(), key);
        }
        if let Some(old) = old {
            self.vault.remove(&old);
        }
        drop(stored);
        Ok(self.view())
    }

    pub fn inference_key(&self, profile: &Profile) -> Result<Option<Secret>> {
        if profile.auth == Auth::None {
            return Ok(None);
        }
        let stored = self.stored.lock().unwrap();
        let current = stored
            .settings
            .profiles
            .iter()
            .find(|p| p.id == profile.id)
            .filter(|p| p.same_route(profile))
            .ok_or_else(|| Error::message("error.connection_changed"))?;
        self.key(&stored, &profile.id, current.credential.as_deref())
            .map(Some)
    }

    pub fn catalog_connection(
        &self,
        mut draft: Profile,
        key: Option<Secret>,
        clear_key: bool,
    ) -> Result<(Profile, Option<Secret>)> {
        draft.normalize_route()?;
        if draft.auth == Auth::None || clear_key {
            return Ok((draft, None));
        }
        if let Some(key) = key {
            validate_key(&key)?;
            return Ok((draft, Some(key)));
        }

        let (session_key, reference) = {
            let stored = self.stored.lock().unwrap();
            let current = stored
                .settings
                .profiles
                .iter()
                .find(|profile| profile.id == draft.id && profile.binding() == draft.binding());
            let Some(current) = current else {
                return Ok((draft, None));
            };
            (
                stored.session_keys.get(&current.id).cloned(),
                current.credential.clone(),
            )
        };
        let key = session_key.or_else(|| reference.and_then(|id| self.vault.get(&id).ok()));
        Ok((draft, key))
    }

    pub fn test_draft_connection(
        &self,
        mut draft: Profile,
        key: Option<Secret>,
        clear_key: bool,
    ) -> Result<(Profile, Option<Secret>)> {
        if draft.name.trim().is_empty() {
            draft.name = "Draft".to_owned();
        }
        draft.normalize()?;
        if draft.auth == Auth::None {
            return Ok((draft, None));
        }
        if clear_key {
            return Err(Error::message("error.key_required"));
        }
        if let Some(key) = key {
            validate_key(&key)?;
            return Ok((draft, Some(key)));
        }

        let stored = self.stored.lock().unwrap();
        let current = stored
            .settings
            .profiles
            .iter()
            .find(|profile| profile.id == draft.id && profile.binding() == draft.binding())
            .ok_or_else(|| Error::message("error.key_required"))?;
        let secret = self.key(&stored, &current.id, current.credential.as_deref())?;
        Ok((draft, Some(secret)))
    }

    pub fn has_search_key(&self, provider: SearchProvider) -> bool {
        let stored = self.stored.lock().unwrap();
        stored.session_keys.contains_key(provider.credential_slot())
            || stored.settings.search_credentials.contains_key(&provider)
    }

    pub fn search_key(&self, provider: SearchProvider) -> Result<Secret> {
        let stored = self.stored.lock().unwrap();
        self.key(
            &stored,
            provider.credential_slot(),
            stored
                .settings
                .search_credentials
                .get(&provider)
                .map(String::as_str),
        )
        .map_err(|_| Error::message("error.search_key").with("provider", provider.name()))
    }

    pub fn set_shortcut(&self, shortcut: String) -> Result<()> {
        self.update(|next| {
            next.shortcut = shortcut;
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
        self.stored.lock().unwrap().settings.audio.clone()
    }

    pub fn save_audio_settings(&self, mut audio: AudioSettings) -> Result<SettingsView> {
        audio.normalize()?;
        self.update(|next| {
            next.audio = audio;
            Ok(())
        })?;
        Ok(self.view())
    }

    pub fn save_fish_audio_key(
        &self,
        key: Option<Secret>,
        session_only: bool,
    ) -> Result<SettingsView> {
        let mut stored = self.stored.lock().unwrap();
        let staged =
            self.stage_key(key.as_deref().map(String::as_str), session_only, FISH_AUDIO_SLOT)?;
        let mut next = stored.settings.clone();
        let old = match &staged {
            Some(reference) => next.fish_audio_credential.replace(reference.clone()),
            None => next.fish_audio_credential.take(),
        };
        self.commit(&mut stored, next, staged.as_deref())?;
        stored.session_keys.remove(FISH_AUDIO_SLOT);
        if let Some(key) = key.filter(|_| session_only) {
            stored.session_keys.insert(FISH_AUDIO_SLOT.to_owned(), key);
        }
        if let Some(old) = old {
            self.vault.remove(&old);
        }
        drop(stored);
        Ok(self.view())
    }

    pub fn has_fish_audio_key(&self) -> bool {
        let stored = self.stored.lock().unwrap();
        stored.session_keys.contains_key(FISH_AUDIO_SLOT)
            || stored.settings.fish_audio_credential.is_some()
    }

    pub fn fish_audio_key(&self) -> Result<Secret> {
        let stored = self.stored.lock().unwrap();
        self.key(
            &stored,
            FISH_AUDIO_SLOT,
            stored.settings.fish_audio_credential.as_deref(),
        )
        .map_err(|_| Error::message("error.fish_key_missing"))
    }

    pub fn resolve_fish_audio_key(&self, draft_key: Option<Secret>, clear_key: bool) -> Result<Secret> {
        if clear_key {
            return Err(Error::message("error.fish_key_missing"));
        }
        if let Some(key) = draft_key {
            validate_key(&key)?;
            return Ok(key);
        }
        self.fish_audio_key()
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

    fn update(&self, change: impl FnOnce(&mut Settings) -> Result<()>) -> Result<()> {
        let mut stored = self.stored.lock().unwrap();
        let mut next = stored.settings.clone();
        change(&mut next)?;
        self.commit(&mut stored, next, None)
    }

    fn key(&self, stored: &Stored, id: &str, reference: Option<&str>) -> Result<Secret> {
        if let Some(key) = stored.session_keys.get(id) {
            return Ok(key.clone());
        }
        let reference = reference.ok_or_else(|| Error::message("error.key_required"))?;
        self.vault.get(reference)
    }

    fn stage_key(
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

    fn commit(&self, stored: &mut Stored, next: Settings, staged: Option<&str>) -> Result<()> {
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

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let failed = || Error::message("error.local_write");
    let parent = path.parent().ok_or_else(failed)?;
    fs::create_dir_all(parent).map_err(|_| failed())?;
    let mut staging = tempfile::NamedTempFile::new_in(parent).map_err(|_| failed())?;
    staging.write_all(bytes).map_err(|_| failed())?;
    staging.as_file().sync_all().map_err(|_| failed())?;
    staging.persist(path).map_err(|_| failed())?;
    Ok(())
}
