use super::{Assistant, types::secret_str};
use crate::{
    Error, Result,
    config::{Auth, Profile, Provider, Secret},
    provider::{self, CatalogModel, Input, ToolChoice},
};
use std::{sync::Arc, time::Duration};

const CATALOG_TIME: Duration = Duration::from_secs(6);

impl Assistant {
    pub async fn list_models(
        self: &Arc<Self>,
        profile: Profile,
        key: Option<Secret>,
        clear_key: bool,
    ) -> Result<Vec<CatalogModel>> {
        let app = self.clone();
        let (profile, key) = tokio::task::spawn_blocking(move || {
            app.config.catalog_connection(profile, key, clear_key)
        })
        .await
        .map_err(|_| Error::message("error.connection_access"))??;
        let (key, unread) = match key {
            Ok(key) => (key, None),
            Err(error) => (None, Some(error)),
        };
        let listed = tokio::time::timeout(
            CATALOG_TIME,
            provider::list_models(&self.client, &profile, secret_str(&key)),
        )
        .await
        .map_err(|_| Error::message("error.network_timeout"))?;
        match listed {
            // Refused without a key: say that one is needed, or why the saved one wasn't sent.
            Err(error)
                if error.0.key == "error.http_auth"
                    && key.is_none()
                    && profile.auth != Auth::None =>
            {
                Err(unread.unwrap_or_else(|| Error::message("error.key_required")))
            }
            listed => listed,
        }
    }

    pub async fn test_connection(self: &Arc<Self>, id: String) -> Result<()> {
        let app = self.clone();
        let (profile, key) = tokio::task::spawn_blocking(move || {
            let profile = app.config.profile(&id)?;
            let key = app.config.inference_key(&profile)?;
            Ok::<_, Error>((profile, key))
        })
        .await
        .map_err(|_| Error::message("error.connection_access"))??;
        self.probe_connection(&profile, secret_str(&key)).await
    }

    pub async fn test_connection_draft(
        self: &Arc<Self>,
        profile: Profile,
        key: Option<Secret>,
        clear_key: bool,
    ) -> Result<()> {
        let app = self.clone();
        let (profile, key) = tokio::task::spawn_blocking(move || {
            app.config.test_draft_connection(profile, key, clear_key)
        })
        .await
        .map_err(|_| Error::message("error.connection_access"))??;
        self.probe_connection(&profile, secret_str(&key)).await
    }

    async fn probe_connection(&self, profile: &Profile, key: Option<&str>) -> Result<()> {
        let message = Input {
            question: "Reply with OK.".into(),
            attachments: vec![],
            skill: None,
            evidence: vec![],
        }
        .message(profile.dialect);
        let mut reply = tokio::time::timeout(
            Duration::from_secs(30),
            provider::infer(
                &self.client,
                profile,
                key,
                std::slice::from_ref(&message),
                &[],
                ToolChoice::None,
                |_| {},
            ),
        )
        .await
        .map_err(|_| Error::message("error.connection_timeout"))??;
        if reply.text.trim().is_empty()
            && profile.provider == Provider::OpenRouter
            && profile.stream
        {
            let mut fallback = profile.clone();
            fallback.stream = false;
            reply = tokio::time::timeout(
                Duration::from_secs(30),
                provider::infer(
                    &self.client,
                    &fallback,
                    key,
                    std::slice::from_ref(&message),
                    &[],
                    ToolChoice::None,
                    |_| {},
                ),
            )
            .await
            .map_err(|_| Error::message("error.connection_timeout"))??;
        }
        if reply.text.trim().is_empty() {
            return Err(Error::message("error.connection_no_text"));
        }
        Ok(())
    }
}
