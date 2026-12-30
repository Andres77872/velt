use super::{
    FISH_AUDIO_SLOT, Secret,
    profile::{Auth, Profile, Provider, SearchProvider},
    schema::SettingsView,
    store::{Config, validate_key},
};
use crate::{Error, Result};
use uuid::Uuid;

impl Config {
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
        profile: Profile,
        key: Option<Secret>,
        session_only: bool,
        clear_key: bool,
    ) -> Result<SettingsView> {
        self.save_profile_inner(profile, key, session_only, clear_key, None)
    }

    /// An explicit, session-only copy for a second model. References in the OS keychain
    /// are bound to one profile and must never be copied or exposed to the interface.
    pub fn add_model_with_session_key(
        &self,
        profile: Profile,
        source: &str,
    ) -> Result<SettingsView> {
        if !profile.id.is_empty() || profile.provider == Provider::Compatible {
            return Err(Error::message("error.connection_changed"));
        }
        self.save_profile_inner(profile, None, true, false, Some(source))
    }

    fn save_profile_inner(
        &self,
        mut profile: Profile,
        key: Option<Secret>,
        session_only: bool,
        clear_key: bool,
        source: Option<&str>,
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
        let valid_key = if let Some(source) = source {
            // Resolve and check under the same lock as the write, including the workspace.
            let origin = stored
                .settings
                .profiles
                .iter()
                .find(|p| p.id == source && p.binding() == profile.binding())
                .ok_or_else(|| Error::message("error.connection_changed"))?;
            Some(self.key(&stored, source, origin.credential.as_deref())?)
        } else {
            key.filter(|_| profile.auth != Auth::None && !clear_key)
        };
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
        self.select_chat_profile(id, None)
    }

    pub(crate) fn selected_profile(&self) -> Option<Profile> {
        let stored = self.stored.lock().unwrap();
        stored
            .settings
            .profiles
            .iter()
            .find(|p| p.id == stored.settings.selected_profile)
            .cloned()
    }

    pub(crate) fn select_chat_profile(&self, id: &str, expected: Option<&Profile>) -> Result<()> {
        self.update(|next| {
            let profile = next
                .profiles
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| Error::message("error.connection_existing"))?;
            if expected.is_some_and(|saved| !saved.same_route(profile)) {
                return Err(Error::message("error.connection_changed"));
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
        let slot = provider.credential_slot();
        self.save_slot_key(slot, key, session_only, |next, staged| match staged {
            Some(reference) => next.search_credentials.insert(provider, reference),
            None => next.search_credentials.remove(&provider),
        })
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

    /// The route of a draft and the key to list its models with. The key is an error when the saved one
    /// can't be read, because a catalog that asks for none still loads.
    pub fn catalog_connection(
        &self,
        mut draft: Profile,
        key: Option<Secret>,
        clear_key: bool,
    ) -> Result<(Profile, Result<Option<Secret>>)> {
        draft.normalize_route()?;
        if draft.auth == Auth::None || clear_key {
            return Ok((draft, Ok(None)));
        }
        if let Some(key) = key {
            validate_key(&key)?;
            return Ok((draft, Ok(Some(key))));
        }

        let (session_key, reference) = {
            let stored = self.stored.lock().unwrap();
            let current = stored
                .settings
                .profiles
                .iter()
                .find(|profile| profile.id == draft.id && profile.binding() == draft.binding());
            let Some(current) = current else {
                return Ok((draft, Ok(None)));
            };
            (
                stored.session_keys.get(&current.id).cloned(),
                current.credential.clone(),
            )
        };
        let key = match (session_key, reference) {
            (Some(key), _) => Ok(Some(key)),
            (None, Some(id)) => self.vault.get(&id).map(Some),
            (None, None) => Ok(None),
        };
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

    pub fn save_fish_audio_key(
        &self,
        key: Option<Secret>,
        session_only: bool,
    ) -> Result<SettingsView> {
        self.save_slot_key(
            FISH_AUDIO_SLOT,
            key,
            session_only,
            |next, staged| match staged {
                Some(reference) => next.fish_audio_credential.replace(reference),
                None => next.fish_audio_credential.take(),
            },
        )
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

    pub fn resolve_fish_audio_key(
        &self,
        draft_key: Option<Secret>,
        clear_key: bool,
    ) -> Result<Secret> {
        if clear_key {
            return Err(Error::message("error.fish_key_missing"));
        }
        if let Some(key) = draft_key {
            validate_key(&key)?;
            return Ok(key);
        }
        self.fish_audio_key()
    }

    fn save_slot_key(
        &self,
        slot: &str,
        key: Option<Secret>,
        session_only: bool,
        replace_ref: impl FnOnce(&mut super::schema::Settings, Option<String>) -> Option<String>,
    ) -> Result<SettingsView> {
        let mut stored = self.stored.lock().unwrap();
        let staged = self.stage_key(key.as_deref().map(String::as_str), session_only, slot)?;
        let mut next = stored.settings.clone();
        let old = replace_ref(&mut next, staged.clone());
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
}
