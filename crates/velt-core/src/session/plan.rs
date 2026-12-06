use super::{
    Assistant,
    types::{Ask, Frozen, Job, MAX_QUESTION, MAX_TURNS, State, Turn},
};
use crate::{
    Error, Result,
    attachments::{Content, INLINE_TEXT_BYTES},
    config::Profile,
    locale::Message,
    provider::{Input, Tool},
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

impl Assistant {
    pub(super) fn prepare(&self, ask: Ask) -> Result<Job> {
        if ask.question.len() > MAX_QUESTION {
            return Err(Error::message("error.question_size"));
        }
        let profile = self.config.profile(&ask.profile_id)?;
        let skill = ask
            .skill
            .as_deref()
            .map(|name| {
                if !self.config.skill_enabled(name) {
                    return Err(Error::message("error.skill_disabled"));
                }
                self.skills.select(name, &ask.references).map(Arc::new)
            })
            .transpose()?;
        let mut state = self.state.lock().unwrap();
        if state.active.is_some() {
            return Err(Error::message("error.turn_active"));
        }
        if state
            .route
            .as_ref()
            .is_some_and(|previous| !previous.same_route(&profile))
        {
            return Err(Error::message("error.turn_route"));
        }
        if state.turns.len() >= MAX_TURNS {
            return Err(Error::message("error.turn_count"));
        }
        if ask.question.trim().is_empty() && state.attachments.is_empty() {
            return Err(Error::message("error.question_required"));
        }
        let input = Input {
            question: if ask.question.trim().is_empty() {
                "Describe the selected context.".into()
            } else {
                ask.question.trim().into()
            },
            attachments: state.attachments.clone(),
            skill,
            evidence: vec![],
            deferred_text: false,
            retained_excerpt: String::new(),
        };
        let mut frozen = self.plan(profile, input, false, ask.voice_mode)?;
        frozen.spoken_ms = ask.spoken_ms;
        state.draft.clear();
        state.attachments.clear();
        Ok(Self::start(&mut state, frozen, false))
    }

    pub(super) fn plan(
        &self,
        profile: Profile,
        mut input: Input,
        omit_search: bool,
        voice_mode: bool,
    ) -> Result<Frozen> {
        input.deferred_text = false;
        let vision = input
            .attachments
            .iter()
            .any(|file| matches!(file.content, Content::Image { .. }));
        if vision && !profile.capabilities.vision {
            return Err(Error::message("error.vision_required"));
        }
        let functions =
            profile.capabilities.functions && (!vision || profile.capabilities.vision_functions);
        let mut tools = Vec::new();
        let mut search_provider = None;
        if profile.tools.web_search && !omit_search {
            if profile.tools.search_provider.is_none()
                && profile.provider.supports_hosted_search()
                && profile.capabilities.hosted_search
                && (!vision || profile.capabilities.vision_search)
            {
                tools.push(Tool::HostedSearch);
            } else if functions {
                let provider = profile.tools.search_provider.unwrap_or_default();
                if self.config.has_search_key(provider) {
                    tools.push(Tool::SearchWeb);
                    search_provider = Some(provider);
                }
            }
        }
        if profile.tools.read_attachment && functions
            && input.attachments.iter().any(|file| matches!(&file.content, Content::Text(text) if text.len() > INLINE_TEXT_BYTES))
        {
            input.deferred_text = true;
            tools.push(Tool::ReadAttachment);
        }
        let expressive_cues = voice_mode && self.config.audio_settings().expressive_cues;
        Ok(Frozen {
            profile,
            input,
            tools,
            search_provider,
            voice_mode,
            expressive_cues,
            spoken_ms: None,
        })
    }

    pub(super) fn prepare_retry(&self, without_search: bool) -> Result<Job> {
        let mut state = self.state.lock().unwrap();
        if state.active.is_some() {
            return Err(Error::message("error.retry_active"));
        }
        let last = state
            .last
            .clone()
            .ok_or_else(|| Error::message("error.retry_missing"))?;
        if state
            .turns
            .last()
            .is_none_or(|turn| !matches!(turn.state, "stopped" | "failed"))
        {
            return Err(Error::message("error.retry_state"));
        }
        let profile = self.config.profile(&last.profile.id)?;
        if !profile.same_route(&last.profile) {
            return Err(Error::message("error.connection_changed"));
        }
        if let Some(skill) = last.input.skill.as_ref() {
            if !self.skills.exists(&skill.name) {
                return Err(Error::message("error.retry_skill_deleted"));
            }
            if !self.config.skill_enabled(&skill.name) {
                return Err(Error::message("error.retry_skill"));
            }
        }
        let omit_search = without_search || last.search_service().is_none();
        let mut frozen = self.plan(profile, last.input, omit_search, last.voice_mode)?;
        frozen.spoken_ms = last.spoken_ms;
        if !without_search
            && (frozen.tools != last.tools || frozen.search_provider != last.search_provider)
        {
            return Err(Error::message("error.retry_tools"));
        }
        Ok(Self::start(&mut state, frozen, true))
    }

    pub(super) fn start(state: &mut State, frozen: Frozen, replace_last: bool) -> Job {
        let id = Uuid::new_v4().to_string();
        let token = CancellationToken::new();
        if replace_last {
            state.turns.pop();
        }
        state.route = Some(frozen.profile.clone());
        state.last = Some(frozen.clone());
        state.active = Some((id.clone(), token.clone()));
        state.context_trimmed = false;
        let search_service = frozen.search_service();
        let mut turn = Turn {
            id: id.clone(),
            question: frozen.input.question.clone(),
            answer: String::new(),
            citations: vec![],
            attachments: frozen
                .input
                .attachments
                .iter()
                .map(|file| file.name.clone())
                .collect(),
            skill: frozen.input.skill.as_ref().map(|skill| skill.name.clone()),
            skill_revision: frozen
                .input
                .skill
                .as_ref()
                .map(|skill| skill.revision.clone()),
            state: "running",
            status: Some(Message::new("turn.connecting")),
            search_service,
            steps: Vec::new(),
            follow_ups: Vec::new(),
            voice_mode: frozen.voice_mode,
            spoken_ms: frozen.spoken_ms,
        };
        turn.open_step("connecting", Message::new("steps.connected"), None);
        state.turns.push(turn);
        state.sequence += 1;
        Job {
            id,
            frozen,
            token,
            history: state.history.clone(),
        }
    }
}
