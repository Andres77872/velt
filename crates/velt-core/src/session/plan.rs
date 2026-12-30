use super::{
    Assistant,
    types::{Ask, Frozen, Job, MAX_QUESTION, MAX_TURNS, State, Turn, TurnCommand},
};
use crate::{
    Error, Result,
    attachments::{Attachment, Content},
    commands::{CommandWebSearch, ContextMode, ParsedInput, parse_invocation, render_command},
    config::Profile,
    locale::Message,
    provider::{Input, Tool},
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Characters of pasted text that stand in the chat for a question nobody typed.
const PASTED_EXCERPT: usize = 280;

/// A question as it leaves the composer: pasted text joins what was typed, as if it were still in the
/// field, so the model gets all of it and a `#` command works on it. Files and images stay apart.
struct Composed {
    text: String,
    /// What the chat shows: the typed text, or the start of the pasted text when nothing was typed.
    shown: String,
    files: Vec<Arc<Attachment>>,
    names: Vec<String>,
}

fn compose(typed: &str, attachments: &[Arc<Attachment>]) -> Composed {
    let mut text = typed.to_owned();
    let mut files = vec![];
    for attachment in attachments {
        match &attachment.content {
            Content::Text(pasted) if attachment.pasted => {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(pasted);
            }
            _ => files.push(attachment.clone()),
        }
    }
    let shown = if typed.is_empty() {
        let start = text.trim();
        match start.char_indices().nth(PASTED_EXCERPT) {
            Some((end, _)) => format!("{}…", start[..end].trim_end()),
            None => start.to_owned(),
        }
    } else {
        typed.to_owned()
    };
    Composed {
        text,
        shown,
        files,
        names: attachments.iter().map(|file| file.name.clone()).collect(),
    }
}

impl Assistant {
    pub(super) fn prepare(&self, ask: Ask) -> Result<Job> {
        if ask.question.chars().count() > MAX_QUESTION {
            return Err(Error::message("error.question_size"));
        }

        let parsed = if ask.voice_mode {
            ParsedInput::Literal(ask.question.clone())
        } else {
            let catalog = self.list_commands();
            parse_invocation(&ask.question, &catalog)
        };

        if let ParsedInput::Command { command, argument } = parsed {
            let (profile, profile_name) = match command.profile_id.as_deref() {
                Some(override_id) => match self.config.profile(override_id) {
                    Ok(overridden) => {
                        let label =
                            (override_id != ask.profile_id).then(|| overridden.name.clone());
                        (overridden, label)
                    }
                    Err(_) => (self.config.profile(&ask.profile_id)?, None),
                },
                None => (self.config.profile(&ask.profile_id)?, None),
            };
            let isolated = command.context_mode == ContextMode::Isolated;
            let omit_search = command.web_search == CommandWebSearch::Off;
            let turn_command = TurnCommand {
                id: command.id.clone(),
                slug: command.slug.clone(),
                icon: command.icon.clone(),
                isolated,
                profile_name,
            };

            let job = {
                let mut state = self.state.lock().unwrap();
                if state.active.is_some() {
                    return Err(Error::message("error.turn_active"));
                }
                if !isolated
                    && state
                        .route
                        .as_ref()
                        .is_some_and(|previous| !previous.same_route(&profile))
                {
                    return Err(Error::message("error.turn_route"));
                }
                if state.turns.len() >= MAX_TURNS {
                    return Err(Error::message("error.turn_count"));
                }
                let composed = compose(&argument, &state.attachments);
                if command.requires_input && composed.text.trim().is_empty() {
                    return Err(Error::message("error.command_input_required")
                        .with("command", format!("#{}", command.slug)));
                }
                let rendered = render_command(&command, &composed.text);
                let input = Input {
                    question: rendered.user_text,
                    attachments: composed.files,
                    skill: None,
                    evidence: vec![],
                };
                let mut frozen = self.plan(profile, input, omit_search, false)?;
                frozen.display_question = if composed.shown.is_empty() {
                    format!("#{}", command.slug)
                } else {
                    composed.shown
                };
                frozen.attachment_names = composed.names;
                frozen.command = Some(turn_command);
                frozen.command_argument = composed.text;
                frozen.command_system = Some(rendered.system);
                frozen.isolated = isolated;
                frozen.skip_follow_ups = true;
                frozen.skip_history_commit = isolated;
                state.draft.clear();
                state.attachments.clear();
                Self::start(&mut state, frozen, false)
            };
            self.command_usage.record_use(&command.id);
            return Ok(job);
        }

        let ParsedInput::Literal(literal_question) = parsed else {
            unreachable!()
        };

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
        if literal_question.trim().is_empty() && state.attachments.is_empty() {
            return Err(Error::message("error.question_required"));
        }
        let mut composed = compose(literal_question.trim(), &state.attachments);
        if composed.text.is_empty() {
            composed.text = "Describe the selected context.".to_owned();
            composed.shown.clone_from(&composed.text);
        }
        let input = Input {
            question: composed.text,
            attachments: composed.files,
            skill,
            evidence: vec![],
        };
        let mut frozen = self.plan(profile, input, false, ask.voice_mode)?;
        frozen.display_question = composed.shown;
        frozen.attachment_names = composed.names;
        frozen.spoken_ms = ask.spoken_ms;
        if !ask.voice_mode {
            state.draft.clear();
        }
        state.attachments.clear();
        Ok(Self::start(&mut state, frozen, false))
    }

    pub(super) fn plan(
        &self,
        profile: Profile,
        input: Input,
        omit_search: bool,
        voice_mode: bool,
    ) -> Result<Frozen> {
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
        if voice_mode && functions {
            tools.push(Tool::EndCall);
        }
        let expressive_cues = voice_mode && self.config.audio_settings().expressive_cues;
        Ok(Frozen {
            profile,
            display_question: input.question.clone(),
            attachment_names: input
                .attachments
                .iter()
                .map(|file| file.name.clone())
                .collect(),
            input,
            tools,
            search_provider,
            voice_mode,
            expressive_cues,
            spoken_ms: None,
            command: None,
            command_argument: String::new(),
            command_system: None,
            isolated: false,
            skip_follow_ups: false,
            skip_history_commit: false,
            regenerates: None,
        })
    }

    pub(super) fn prepare_regeneration(&self, id: &str) -> Result<Job> {
        self.repeat_last(false, Some(id))
    }

    pub(super) fn prepare_retry(&self, without_search: bool) -> Result<Job> {
        self.repeat_last(without_search, None)
    }

    fn repeat_last(&self, without_search: bool, regenerate: Option<&str>) -> Result<Job> {
        let mut state = self.state.lock().unwrap();
        if state.active.is_some() {
            return Err(Error::message("error.retry_active"));
        }
        let last = state
            .last
            .clone()
            .ok_or_else(|| Error::message("error.retry_missing"))?;
        if let Some(id) = regenerate {
            if state
                .turns
                .last()
                .is_none_or(|turn| turn.id != id || turn.state != "complete" || turn.voice_mode)
            {
                return Err(Error::message("error.regenerate_state"));
            }
            if state.turns.len() >= MAX_TURNS {
                return Err(Error::message("error.turn_count"));
            }
        } else if state
            .turns
            .last()
            .is_none_or(|turn| !matches!(turn.state, "stopped" | "failed"))
        {
            return Err(Error::message("error.retry_state"));
        }

        let replaces = regenerate.map(str::to_owned).or(last.regenerates.clone());
        if let Some(turn_cmd) = last.command.as_ref() {
            let current = self
                .commands
                .get(&turn_cmd.id, self.config.language(), &self.command_usage)
                .ok_or_else(|| Error::message("error.retry_command_deleted"))?;
            if !current.enabled {
                return Err(Error::message("error.retry_command_disabled"));
            }
            let profile = self.config.profile(&last.profile.id)?;
            if (!last.isolated || replaces.is_some()) && !profile.same_route(&last.profile) {
                return Err(Error::message("error.connection_changed"));
            }
            let rendered = render_command(&current, &last.command_argument);
            let mut input = last.input.clone();
            input.question = rendered.user_text;
            let omit_search = without_search
                || current.web_search == CommandWebSearch::Off
                || last.search_service().is_none();
            let mut frozen = self.plan(profile, input, omit_search, false)?;
            if regenerate.is_some()
                && (frozen.tools != last.tools || frozen.search_provider != last.search_provider)
            {
                return Err(Error::message("error.retry_tools"));
            }
            frozen.display_question = last.display_question.clone();
            frozen.attachment_names = last.attachment_names.clone();
            frozen.command_argument = last.command_argument.clone();
            frozen.command = Some(TurnCommand {
                id: current.id,
                slug: current.slug,
                icon: current.icon,
                isolated: last.isolated,
                profile_name: turn_cmd.profile_name.clone(),
            });
            frozen.command_system = Some(rendered.system);
            frozen.isolated = last.isolated;
            frozen.skip_follow_ups = true;
            frozen.skip_history_commit = last.skip_history_commit;
            frozen.regenerates = replaces;
            return Ok(Self::start(&mut state, frozen, regenerate.is_none()));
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
        frozen.display_question = last.display_question;
        frozen.attachment_names = last.attachment_names;
        frozen.spoken_ms = last.spoken_ms;
        if !without_search
            && (frozen.tools != last.tools || frozen.search_provider != last.search_provider)
        {
            return Err(Error::message("error.retry_tools"));
        }
        frozen.regenerates = replaces;
        Ok(Self::start(&mut state, frozen, regenerate.is_none()))
    }

    pub(super) fn start(state: &mut State, frozen: Frozen, replace_last: bool) -> Job {
        let id = Uuid::new_v4().to_string();
        let token = CancellationToken::new();
        if replace_last {
            state.turns.pop();
        }
        if !frozen.skip_history_commit {
            state.route = Some(frozen.profile.clone());
        }
        state.last = Some(frozen.clone());
        state.active = Some((id.clone(), token.clone()));
        state.context_trimmed = false;
        let search_service = frozen.search_service();
        let mut turn = Turn {
            id: id.clone(),
            alternative: frozen.regenerates.is_some(),
            profile_id: frozen.profile.id.clone(),
            question: frozen.display_question.clone(),
            answer: String::new(),
            citations: vec![],
            attachments: frozen.attachment_names.clone(),
            skill: frozen.input.skill.as_ref().map(|skill| skill.name.clone()),
            skill_revision: frozen
                .input
                .skill
                .as_ref()
                .map(|skill| skill.revision.clone()),
            command: frozen.command.clone(),
            state: "running",
            status: Some(Message::new("turn.connecting")),
            search_service,
            steps: Vec::new(),
            follow_ups: Vec::new(),
            voice_mode: frozen.voice_mode,
            end_call: false,
            spoken_ms: frozen.spoken_ms,
        };
        turn.open_step("connecting", Message::new("steps.connected"), None);
        state.turns.push(turn);
        state.sequence += 1;
        let history = state
            .history
            .iter()
            .filter(|replay| Some(&replay.id) != frozen.regenerates.as_ref())
            .cloned()
            .collect();
        Job {
            id,
            frozen,
            token,
            history,
        }
    }
}
