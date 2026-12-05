use crate::{
    Error, Result,
    attachments::{
        Attachment, AttachmentView, Content, INLINE_TEXT_BYTES, MAX_ATTACHMENTS, MAX_TURN_BYTES,
        prefix,
    },
    config::{Config, Profile, Provider, SearchProvider, Secret},
    locale::Message,
    provider::{
        self, Call, CatalogModel, Citation, Evidence, Input, Reply, Signal, Tool, ToolChoice,
    },
    search,
    skills::Skills,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const SESSION_BYTES: usize = 32 * 1024 * 1024;
const REPLAY_BYTES: usize = 10 * 1024 * 1024;
const REPLAY_TEXT_BYTES: usize = 192 * 1024;
const MAX_TURNS: usize = 64;
const MAX_QUESTION: usize = 16 * 1024;
const MAX_ANSWER: usize = 256 * 1024;
const ATTEMPT_TIME: Duration = Duration::from_secs(75);

#[derive(Clone, Deserialize)]
pub struct Ask {
    pub profile_id: String,
    pub question: String,
    #[serde(default)]
    pub skill: Option<String>,
    #[serde(default)]
    pub references: Vec<String>,
    #[serde(default)]
    pub voice_mode: bool,
}

#[derive(Clone, Debug)]
pub enum TurnLifecycle {
    Started { id: String, voice_mode: bool },
    Delta { id: String, text: String },
    ToolStarted { id: String },
    AnswerReset { id: String },
    Complete { id: String, answer: String },
    Stopped { id: String },
    Failed { id: String, status: Message },
}

#[derive(Clone, Serialize)]
pub struct Turn {
    pub id: String,
    pub question: String,
    pub answer: String,
    pub citations: Vec<Citation>,
    pub attachments: Vec<String>,
    pub skill: Option<String>,
    pub skill_revision: Option<String>,
    pub state: &'static str,
    pub status: Option<Message>,
    pub search_service: Option<&'static str>,
}

#[derive(Clone, Serialize)]
pub struct Snapshot {
    pub sequence: u64,
    pub profile_id: Option<String>,
    pub draft: String,
    pub attachments: Vec<AttachmentView>,
    pub turns: Vec<Turn>,
    pub active_id: Option<String>,
    pub context_trimmed: bool,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Snapshot {
        snapshot: Snapshot,
    },
    Delta {
        sequence: u64,
        id: String,
        text: String,
    },
}

struct Replay {
    input: Input,
    after: Vec<Value>,
    bytes: usize,
    text_bytes: usize,
}

#[derive(Clone)]
struct Frozen {
    profile: Profile,
    input: Input,
    tools: Vec<Tool>,
    search_provider: Option<SearchProvider>,
    voice_mode: bool,
    expressive_cues: bool,
}

impl Frozen {
    fn search_service(&self) -> Option<&'static str> {
        if let Some(provider) = self.search_provider {
            Some(provider.name())
        } else if self.tools.contains(&Tool::HostedSearch) {
            Some(if self.profile.provider == Provider::Anthropic {
                "Anthropic"
            } else {
                "OpenAI"
            })
        } else {
            None
        }
    }
}

struct Job {
    id: String,
    frozen: Frozen,
    token: CancellationToken,
    history: Vec<Arc<Replay>>,
}

#[derive(Default)]
struct State {
    sequence: u64,
    draft: String,
    route: Option<Profile>,
    attachments: Vec<Arc<Attachment>>,
    turns: Vec<Turn>,
    history: Vec<Arc<Replay>>,
    active: Option<(String, CancellationToken)>,
    last: Option<Frozen>,
    context_trimmed: bool,
}

impl State {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            sequence: self.sequence,
            profile_id: self.route.as_ref().map(|profile| profile.id.clone()),
            draft: self.draft.clone(),
            attachments: self
                .attachments
                .iter()
                .map(|attachment| attachment.view())
                .collect(),
            turns: self.turns.clone(),
            active_id: self.active.as_ref().map(|(id, _)| id.clone()),
            context_trimmed: self.context_trimmed,
        }
    }

    fn matches(&self, id: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|(current, _)| current == id)
    }
}

pub struct Assistant {
    pub config: Config,
    pub skills: Skills,
    client: Client,
    state: Mutex<State>,
    notify: Box<dyn Fn(Event) + Send + Sync>,
    lifecycle: tokio::sync::broadcast::Sender<TurnLifecycle>,
}

impl Assistant {
    pub fn new(
        config: Config,
        skills: Skills,
        notify: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Self> {
        let (lifecycle, _) = tokio::sync::broadcast::channel(2048);
        Ok(Self {
            config,
            skills,
            client: provider::client()?,
            state: Mutex::default(),
            notify: Box::new(notify),
            lifecycle,
        })
    }

    pub fn subscribe_lifecycle(&self) -> tokio::sync::broadcast::Receiver<TurnLifecycle> {
        self.lifecycle.subscribe()
    }

    pub fn turn_answer(&self, id: &str) -> Result<String> {
        let state = self.state.lock().unwrap();
        state
            .turns
            .iter()
            .find(|turn| turn.id == id)
            .map(|turn| turn.answer.clone())
            .filter(|answer| !answer.trim().is_empty())
            .ok_or_else(|| Error::message("error.audio_empty_text"))
    }

    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap().snapshot()
    }

    pub fn save_draft(&self, text: String) {
        let mut state = self.state.lock().unwrap();
        state.draft = prefix(&text, MAX_QUESTION).to_owned();
    }

    pub fn add_attachment(&self, attachment: Attachment) -> Result<Snapshot> {
        self.add_attachments(vec![attachment])
    }

    pub fn add_attachments(&self, attachments: Vec<Attachment>) -> Result<Snapshot> {
        let mut state = self.state.lock().unwrap();
        let existing_bytes: usize = state.attachments.iter().map(|file| file.bytes()).sum();
        let incoming_bytes: usize = attachments.iter().map(|file| file.bytes()).sum();
        if state.attachments.len() + attachments.len() > MAX_ATTACHMENTS
            || existing_bytes.saturating_add(incoming_bytes) > MAX_TURN_BYTES
        {
            return Err(Error::message("error.attachment_limit"));
        }
        for mut attachment in attachments {
            attachment.name = unique_attachment_name(&state.attachments, &attachment.name);
            state.attachments.push(Arc::new(attachment));
        }
        state.sequence += 1;
        Ok(state.snapshot())
    }

    pub fn attachment_image(&self, id: &str) -> Result<(Vec<u8>, &'static str)> {
        let state = self.state.lock().unwrap();
        state
            .attachments
            .iter()
            .find(|file| file.id == id)
            .and_then(|file| file.image_data())
            .map(|(bytes, media_type)| (bytes.to_vec(), media_type))
            .ok_or_else(|| Error::message("error.image_body"))
    }

    pub fn remove_attachment(&self, id: &str) -> Snapshot {
        let mut state = self.state.lock().unwrap();
        state.attachments.retain(|file| file.id != id);
        state.sequence += 1;
        state.snapshot()
    }

    pub fn new_chat(&self) -> Snapshot {
        let mut state = self.state.lock().unwrap();
        if let Some((_, token)) = &state.active {
            token.cancel();
        }
        *state = State {
            sequence: state.sequence + 1,
            ..State::default()
        };
        state.snapshot()
    }

    pub fn stop(&self) -> Snapshot {
        let mut stopped_id = None;
        let snapshot = {
            let mut state = self.state.lock().unwrap();
            if let Some((id, token)) = state.active.take() {
                token.cancel();
                stopped_id = Some(id);
                if let Some(turn) = state.turns.last_mut() {
                    turn.state = "stopped";
                    turn.status = Some(Message::new("turn.stopped"));
                }
                state.sequence += 1;
            }
            state.snapshot()
        };
        if let Some(id) = stopped_id {
            let _ = self.lifecycle.send(TurnLifecycle::Stopped { id });
        }
        snapshot
    }

    pub fn citation_url(&self, id: &str, source: &str) -> Result<String> {
        let state = self.state.lock().unwrap();
        state
            .turns
            .iter()
            .find(|turn| turn.id == id)
            .and_then(|turn| turn.citations.iter().find(|citation| citation.id == source))
            .and_then(|citation| provider::safe_url(&citation.url))
            .ok_or_else(|| Error::message("error.citation_missing"))
    }

    pub async fn ask(self: &Arc<Self>, ask: Ask) -> Result<Snapshot> {
        let app = self.clone();
        let job = tokio::task::spawn_blocking(move || app.prepare(ask))
            .await
            .map_err(|_| Error::message("error.turn_prepare"))??;
        Ok(self.launch(job))
    }

    pub async fn retry(self: &Arc<Self>, without_search: bool) -> Result<Snapshot> {
        let app = self.clone();
        let job = tokio::task::spawn_blocking(move || app.prepare_retry(without_search))
            .await
            .map_err(|_| Error::message("error.retry_prepare"))??;
        Ok(self.launch(job))
    }

    pub async fn list_models(
        self: &Arc<Self>,
        profile: Profile,
        key: Option<Secret>,
        clear_key: bool,
    ) -> Vec<CatalogModel> {
        let app = self.clone();
        tokio::time::timeout(Duration::from_secs(6), async {
            let prepared = tokio::task::spawn_blocking(move || {
                app.config.catalog_connection(profile, key, clear_key)
            })
            .await;
            let Ok(Ok((profile, key))) = prepared else {
                return Vec::new();
            };
            provider::list_models(&self.client, &profile, secret_str(&key))
                .await
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default()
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
            deferred_text: false,
            retained_excerpt: String::new(),
        }
        .message(profile.dialect);
        let reply = tokio::time::timeout(
            Duration::from_secs(30),
            provider::infer(
                &self.client,
                profile,
                key,
                &[message],
                &[],
                ToolChoice::None,
                |_| {},
            ),
        )
        .await
        .map_err(|_| Error::message("error.connection_timeout"))??;
        if reply.text.trim().is_empty() {
            return Err(Error::message("error.connection_no_text"));
        }
        Ok(())
    }

    fn prepare(&self, ask: Ask) -> Result<Job> {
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
        let frozen = self.plan(profile, input, false, ask.voice_mode)?;
        state.draft.clear();
        state.attachments.clear();
        Ok(Self::start(&mut state, frozen, false))
    }

    fn plan(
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
        })
    }

    fn prepare_retry(&self, without_search: bool) -> Result<Job> {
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
        let frozen = self.plan(profile, last.input, omit_search, last.voice_mode)?;
        if !without_search
            && (frozen.tools != last.tools || frozen.search_provider != last.search_provider)
        {
            return Err(Error::message("error.retry_tools"));
        }
        Ok(Self::start(&mut state, frozen, true))
    }

    fn start(state: &mut State, frozen: Frozen, replace_last: bool) -> Job {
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
        state.turns.push(Turn {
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
        });
        state.sequence += 1;
        Job {
            id,
            frozen,
            token,
            history: state.history.clone(),
        }
    }

    fn launch(self: &Arc<Self>, job: Job) -> Snapshot {
        let snapshot = self.snapshot();
        let _ = self.lifecycle.send(TurnLifecycle::Started {
            id: job.id.clone(),
            voice_mode: job.frozen.voice_mode,
        });
        let app = self.clone();
        tokio::spawn(async move {
            let work = tokio::time::timeout(ATTEMPT_TIME, app.work(&job));
            let result = tokio::select! {
                _ = job.token.cancelled() => return,
                result = work => result.unwrap_or_else(|_| Err(Error::message("error.turn_timeout"))),
            };
            app.finish(&job.id, result);
        });
        snapshot
    }

    async fn work(self: &Arc<Self>, job: &Job) -> Result<(Reply, Replay)> {
        let app = self.clone();
        let profile = job.frozen.profile.clone();
        let key = tokio::task::spawn_blocking(move || app.config.inference_key(&profile))
            .await
            .map_err(|_| Error::message("error.credential_access"))??;
        let mut input = job.frozen.input.clone();
        let history = self.history_for(job, &input)?;
        let profile = &job.frozen.profile;
        let mut retry_empty = profile.provider == Provider::OpenRouter && profile.stream;
        let mut messages = vec![];
        for turn in history {
            messages.push(turn.input.message(profile.dialect));
            messages.extend_from_slice(&turn.after);
        }
        messages.push(input.message(profile.dialect));
        let tools = job.frozen.tools.as_slice();
        let mut after = vec![];
        let mut reply = self
            .request(
                job,
                secret_str(&key),
                &messages,
                tools,
                ToolChoice::Auto,
                &mut retry_empty,
            )
            .await?;
        let mut prior_text = String::new();
        let mut prior_citations = vec![];
        let mut client_tool_used = false;
        if reply.search_failed {
            return Err(Error::message("error.provider_search_empty"));
        }
        if reply.paused || !reply.calls.is_empty() {
            let (continuation_tools, choice) = if reply.paused {
                if !tools.contains(&Tool::HostedSearch) || !reply.calls.is_empty() {
                    return Err(Error::message("error.tool_permission"));
                }
                prior_text = std::mem::take(&mut reply.text);
                prior_citations = std::mem::take(&mut reply.citations);
                after.append(&mut reply.items);
                let choice = if reply.searched {
                    ToolChoice::None
                } else {
                    ToolChoice::Auto
                };
                (&[Tool::HostedSearch][..], choice)
            } else {
                let (tool, call) = validate_call(tools, &reply.calls)?;
                let output = match tool {
                    Tool::ReadAttachment => {
                        let excerpt = read_attachment(&input, call)?;
                        input.retained_excerpt = excerpt.clone();
                        excerpt
                    }
                    Tool::SearchWeb => {
                        let args: SearchArgs = serde_json::from_value(call.args.clone())
                            .map_err(|_| Error::message("error.search_arguments"))?;
                        let provider = job
                            .frozen
                            .search_provider
                            .ok_or_else(|| Error::message("error.tool_unavailable"))?;
                        input.evidence = self.retrieve(&job.id, provider, &args.query).await?;
                        search::evidence_json(&input.evidence)
                    }
                    Tool::HostedSearch => return Err(Error::message("error.tool_unavailable")),
                };
                let result = provider::tool_result(profile.dialect, &call.id, &output);
                prior_citations = std::mem::take(&mut reply.citations);
                for citation in &mut prior_citations {
                    citation.end = None;
                }
                after.append(&mut reply.items);
                after.push(result);
                client_tool_used = true;
                self.reset_answer(&job.id);
                (tools, ToolChoice::None)
            };
            messages.extend_from_slice(&after);
            reply = self
                .request(
                    job,
                    secret_str(&key),
                    &messages,
                    continuation_tools,
                    choice,
                    &mut retry_empty,
                )
                .await?;
            if reply.paused || !reply.calls.is_empty() {
                return Err(Error::message("error.tool_budget"));
            }
        }
        if reply.search_failed {
            return Err(Error::message("error.provider_search_empty"));
        }
        if !prior_text.is_empty() || !prior_citations.is_empty() {
            for mut citation in reply.citations.drain(..) {
                citation.end = citation.end.map(|end| end + prior_text.chars().count());
                prior_citations.push(citation);
            }
            for (index, citation) in prior_citations.iter_mut().enumerate() {
                citation.id = format!("S{}", index + 1);
            }
            reply.text = prior_text + &reply.text;
            reply.citations = prior_citations;
        }
        if reply.text.trim().is_empty() {
            return Err(Error::message("error.answer_empty"));
        }
        if !input.evidence.is_empty() {
            reply.citations = input
                .evidence
                .iter()
                .map(|item| item.source.clone())
                .collect();
        }
        input.deferred_text = false;
        if client_tool_used {
            // The raw call and result belong to the in-flight turn. Later prompts can replay
            // the answer and bounded evidence with a different set of available tools.
            after = vec![provider::assistant_text(profile.dialect, &reply.text)];
        } else {
            after.append(&mut reply.items);
        }
        let text_bytes = after
            .iter()
            .map(|value| value.to_string().len())
            .sum::<usize>()
            + input.question.len()
            + input.retained_excerpt.len()
            + input.skill.as_ref().map_or(0, |skill| skill.bytes())
            + input
                .attachments
                .iter()
                .filter_map(|file| match &file.content {
                    Content::Text(text) => Some(text.len()),
                    _ => None,
                })
                .sum::<usize>()
            + input
                .evidence
                .iter()
                .map(|item| item.excerpt.len())
                .sum::<usize>();
        let bytes = input.bytes() + text_bytes;
        Ok((
            reply,
            Replay {
                input,
                after,
                bytes,
                text_bytes,
            },
        ))
    }

    fn history_for<'a>(&self, job: &'a Job, input: &Input) -> Result<&'a [Arc<Replay>]> {
        let mut bytes = input.bytes();
        let mut text_bytes =
            input.question.len() + input.skill.as_ref().map_or(0, |skill| skill.bytes());
        let mut keep = 0;
        for turn in job.history.iter().rev() {
            if bytes + turn.bytes > REPLAY_BYTES || text_bytes + turn.text_bytes > REPLAY_TEXT_BYTES
            {
                break;
            }
            bytes += turn.bytes;
            text_bytes += turn.text_bytes;
            keep += 1;
        }
        if keep < job.history.len() {
            self.update(&job.id, |state| state.context_trimmed = true);
        }
        Ok(&job.history[job.history.len() - keep..])
    }

    async fn retrieve(
        self: &Arc<Self>,
        id: &str,
        provider: SearchProvider,
        query: &str,
    ) -> Result<Vec<Evidence>> {
        self.status(
            id,
            Message::new("turn.search_external").with("provider", provider.name()),
        );
        let app = self.clone();
        let key = tokio::task::spawn_blocking(move || app.config.search_key(provider))
            .await
            .map_err(|_| Error::message("error.credential_access"))??;
        search::retrieve(&self.client, provider, key.as_str(), query).await
    }

    async fn request(
        &self,
        job: &Job,
        key: Option<&str>,
        messages: &[Value],
        tools: &[Tool],
        choice: ToolChoice,
        retry_empty: &mut bool,
    ) -> Result<Reply> {
        let profile = &job.frozen.profile;
        self.status(&job.id, Message::new("turn.waiting"));
        let reply = provider::infer_with_voice(
            &self.client,
            profile,
            key,
            messages,
            tools,
            choice,
            job.frozen.voice_mode,
            job.frozen.expressive_cues,
            |signal| match signal {
                Signal::Text(text) => self.delta(&job.id, text),
                Signal::Searching => {
                    let _ = self.lifecycle.send(TurnLifecycle::ToolStarted {
                        id: job.id.clone(),
                    });
                    self.status(&job.id, Message::new("turn.search_web"));
                }
            },
        )
        .await?;
        if *retry_empty
            && reply.text.trim().is_empty()
            && reply.calls.is_empty()
            && !reply.paused
            && !reply.search_failed
        {
            *retry_empty = false;
            self.status(&job.id, Message::new("turn.retry_empty"));
            let mut fallback = profile.clone();
            fallback.stream = false;
            return provider::infer_with_voice(
                &self.client,
                &fallback,
                key,
                messages,
                tools,
                choice,
                job.frozen.voice_mode,
                job.frozen.expressive_cues,
                |_| {},
            )
            .await;
        }
        Ok(reply)
    }

    fn delta(&self, id: &str, text: String) {
        if text.is_empty() {
            return;
        }
        let event = {
            let mut state = self.state.lock().unwrap();
            if !state.matches(id) {
                return;
            }
            let turn = state.turns.last_mut().unwrap();
            let text = prefix(&text, MAX_ANSWER.saturating_sub(turn.answer.len()));
            if text.is_empty() {
                return;
            }
            turn.answer.push_str(text);
            state.sequence += 1;
            Event::Delta {
                sequence: state.sequence,
                id: id.to_owned(),
                text: text.to_owned(),
            }
        };
        (self.notify)(event);
        let _ = self.lifecycle.send(TurnLifecycle::Delta {
            id: id.to_owned(),
            text,
        });
    }

    fn status(&self, id: &str, message: Message) {
        self.update(id, |state| {
            state.turns.last_mut().unwrap().status = Some(message)
        });
    }

    fn reset_answer(&self, id: &str) {
        let _ = self.lifecycle.send(TurnLifecycle::AnswerReset { id: id.to_owned() });
        self.update(id, |state| state.turns.last_mut().unwrap().answer.clear());
    }

    fn update(&self, id: &str, change: impl FnOnce(&mut State)) {
        let snapshot = {
            let mut state = self.state.lock().unwrap();
            if !state.matches(id) {
                return;
            }
            change(&mut state);
            state.sequence += 1;
            state.snapshot()
        };
        (self.notify)(Event::Snapshot { snapshot });
    }

    fn finish(&self, id: &str, result: Result<(Reply, Replay)>) {
        let lifecycle_event = match &result {
            Ok((reply, _)) => TurnLifecycle::Complete {
                id: id.to_owned(),
                answer: prefix(&reply.text, MAX_ANSWER).to_owned(),
            },
            Err(error) => TurnLifecycle::Failed {
                id: id.to_owned(),
                status: error.0.clone(),
            },
        };
        self.update(id, |state| {
            state.active = None;
            let turn = state.turns.last_mut().unwrap();
            match result {
                Ok((reply, replay)) => {
                    turn.state = "complete";
                    turn.status = None;
                    turn.answer = prefix(&reply.text, MAX_ANSWER).to_owned();
                    turn.citations = reply.citations;
                    state.history.push(Arc::new(replay));
                    let bytes: usize = state.history.iter().map(|entry| entry.bytes).sum();
                    let mut remaining = bytes;
                    let mut remove = 0;
                    for entry in &state.history {
                        if remaining <= SESSION_BYTES {
                            break;
                        }
                        remaining -= entry.bytes;
                        remove += 1;
                    }
                    if remove > 0 {
                        state.history.drain(..remove);
                        state.context_trimmed = true;
                    }
                }
                Err(error) => {
                    turn.state = "failed";
                    turn.status = Some(error.0);
                }
            }
        });
        let _ = self.lifecycle.send(lifecycle_event);
    }
}

fn secret_str(key: &Option<Secret>) -> Option<&str> {
    key.as_deref().map(String::as_str)
}

fn unique_attachment_name(existing: &[Arc<Attachment>], base: &str) -> String {
    if !existing.iter().any(|file| file.name == base) {
        return base.to_owned();
    }
    let (stem, ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.len() <= 8 => (s, Some(e)),
        _ => (base, None),
    };
    for n in 2..=99 {
        let candidate = match ext {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} {n}"),
        };
        if !existing.iter().any(|file| file.name == candidate) {
            return candidate;
        }
    }
    base.to_owned()
}

fn validate_call<'a>(tools: &[Tool], calls: &'a [Call]) -> Result<(Tool, &'a Call)> {
    let [call] = calls else {
        return Err(Error::message("error.one_tool_call"));
    };
    let tool = tools
        .iter()
        .copied()
        .find(|tool| tool.function_name() == Some(call.name.as_str()))
        .ok_or_else(|| Error::message("error.tool_permission"))?;
    Ok((tool, call))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    attachment_id: String,
    start_line: usize,
    end_line: usize,
}

fn read_attachment(input: &Input, call: &Call) -> Result<String> {
    let args: ReadArgs = serde_json::from_value(call.args.clone())
        .map_err(|_| Error::message("error.line_range"))?;
    if args.start_line == 0
        || args.end_line < args.start_line
        || args.end_line - args.start_line >= 200
    {
        return Err(Error::message("error.line_limit"));
    }
    let text = input
        .attachments
        .iter()
        .find_map(|file| {
            if file.id == args.attachment_id
                && let Content::Text(text) = &file.content
            {
                Some(text)
            } else {
                None
            }
        })
        .ok_or_else(|| Error::message("error.text_unavailable"))?;
    let text = text
        .lines()
        .skip(args.start_line - 1)
        .take(args.end_line - args.start_line + 1)
        .collect::<Vec<_>>()
        .join("\n");
    Ok(prefix(&text, 16 * 1024).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Vault, provider::mock_http};
    use serde_json::json;

    struct SessionVault;

    impl Vault for SessionVault {
        fn get(&self, _: &str) -> Result<Secret> {
            Err(Error::message("Unexpected vault access"))
        }
        fn put(&self, _: &str, _: &str) -> Result<()> {
            Err(Error::message("Unexpected vault access"))
        }
        fn remove(&self, _: &str) {}
    }

    #[tokio::test]
    async fn openrouter_recovers_empty_synthesis_without_repeating_search() {
        const MODEL_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
        const SEARCH_URL: &str = "https://google.serper.dev/search";
        const TOOL_REPLY: &str = concat!(
            r#"data: {"choices":[{"delta":{"reasoning_details":[{"type":"reasoning.encrypted","data":"fixture-opaque","format":"anthropic-claude-v1","id":"reason-1","index":0}],"tool_calls":[{"index":0,"id":"call_serper_1","type":"function","function":{"name":"search_web","arguments":"{\"query\":\"Rust "}}]}}]}"#,
            "\n\n",
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"release notes\"}"}}]}}]}"#,
            "\n\n",
            r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            "\n\ndata: [DONE]\n\n",
        );
        const SEARCH_REPLY: &str = r#"{"organic":[{"title":"Rust release notes","link":"https://example.com/releases","snippet":"Official release fixture."}]}"#;
        const EMPTY_REPLY: &str = concat!(
            r#"data: {"choices":[{"delta":{"reasoning":"Consider the available sources."},"finish_reason":null}]}"#,
            "\n\n",
            r#"data: {"choices":[{"delta":{"content":""},"finish_reason":"stop"}]}"#,
            "\n\ndata: [DONE]\n\n",
        );
        const CITED_REPLY: &str = r#"{"choices":[{"message":{"role":"assistant","content":"Release details [S1]."},"finish_reason":"stop"}]}"#;
        const DIRECT_REPLY: &str = concat!(
            r#"data: {"choices":[{"delta":{"content":"A direct answer."},"finish_reason":"stop"}]}"#,
            "\n\ndata: [DONE]\n\n",
        );
        mock_http::install(&[
            (MODEL_URL, TOOL_REPLY),
            (SEARCH_URL, SEARCH_REPLY),
            (MODEL_URL, EMPTY_REPLY),
            (MODEL_URL, CITED_REPLY),
            (MODEL_URL, DIRECT_REPLY),
            (MODEL_URL, DIRECT_REPLY),
        ]);

        let root = tempfile::tempdir().unwrap();
        let config =
            Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
        let profile = serde_json::from_value(json!({
            "name":"Fixture", "provider":"open_router", "dialect":"chat_completions",
            "model":"anthropic/claude-sonnet-5.5",
            "capabilities":{"functions":true},
            "tools":{"web_search":true,"search_provider":"serper"}
        }))
        .unwrap();
        let view = config
            .save_profile(
                profile,
                Some(Secret::new("fixture-model-key".into())),
                true,
                false,
            )
            .unwrap();
        config
            .save_search_key(
                SearchProvider::Serper,
                Some(Secret::new("fixture-search-key".into())),
                true,
            )
            .unwrap();
        let profile_id = view.selected_profile;
        let app = Arc::new(
            Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap(),
        );
        let question = "Please look up the latest Rust release and cite the source.";
        let searched = completed_turn(&app, &profile_id, question).await;
        assert_eq!(searched.answer, "Release details [S1].");
        assert_eq!(searched.search_service, Some("Serper.dev"));
        assert_eq!(searched.citations.len(), 1);
        assert_eq!(searched.citations[0].id, "S1");
        assert_eq!(searched.citations[0].url, "https://example.com/releases");

        let direct = completed_turn(&app, &profile_id, "What is an iterator?").await;
        assert_eq!(direct.search_service, Some("Serper.dev"));
        assert_eq!(direct.answer, "A direct answer.");
        assert!(direct.citations.is_empty());

        let mut profile = app.config.profile(&profile_id).unwrap();
        profile.tools.web_search = false;
        app.config
            .save_profile(profile, None, false, false)
            .unwrap();
        let follow_up = completed_turn(&app, &profile_id, "Summarize the earlier source.").await;
        assert_eq!(follow_up.search_service, None);

        let requests = mock_http::take_requests();
        let bodies: Vec<Value> = requests
            .iter()
            .map(|request| {
                serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap()
            })
            .collect();
        assert_eq!(
            bodies[0]["messages"].as_array().unwrap().last().unwrap()["content"],
            question
        );
        assert_eq!(bodies[0]["tool_choice"], "auto");
        assert_eq!(bodies[0]["tools"][0]["function"]["name"], "search_web");
        assert_eq!(
            requests[0].headers()["authorization"],
            "Bearer fixture-model-key"
        );
        assert_eq!(bodies[1], json!({"q":"Rust release notes","num":5}));
        assert_eq!(requests[1].headers()["x-api-key"], "fixture-search-key");
        assert!(!requests[1].headers().contains_key("authorization"));

        assert_eq!(bodies[2]["tools"], bodies[0]["tools"]);
        assert_eq!(bodies[2]["tool_choice"], "none");
        assert_eq!(bodies[2]["stream"], true);
        let messages = bodies[2]["messages"].as_array().unwrap();
        let (result, earlier) = messages.split_last().unwrap();
        let assistant = earlier.last().unwrap();
        assert_eq!(assistant["tool_calls"][0]["id"], "call_serper_1");
        assert_eq!(
            assistant["reasoning_details"],
            json!([{
                "type":"reasoning.encrypted","data":"fixture-opaque","format":"anthropic-claude-v1",
                "id":"reason-1","index":0
            }])
        );
        assert_eq!(result["role"], "tool");
        assert_eq!(result["tool_call_id"], "call_serper_1");
        let evidence: Value = serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
        assert_eq!(evidence[0]["id"], "S1");
        assert_eq!(evidence[0]["url"], "https://example.com/releases");

        let mut expected_retry = bodies[2].clone();
        expected_retry["stream"] = json!(false);
        assert_eq!(bodies[3], expected_retry);
        assert_eq!(bodies[4]["tool_choice"], "auto");
        assert_eq!(bodies[4]["tools"], bodies[0]["tools"]);
        assert_eq!(bodies[4]["stream"], true);
        assert!(bodies[5].get("tools").is_none());
        let history = bodies[5]["messages"].as_array().unwrap();
        assert!(
            history
                .iter()
                .all(|message| message["role"] != "tool" && message.get("tool_calls").is_none())
        );
        assert!(history.iter().any(|message| {
            message["content"]
                .as_str()
                .is_some_and(|content| content.contains("https://example.com/releases"))
        }));
    }

    async fn completed_turn(app: &Arc<Assistant>, profile_id: &str, question: &str) -> Turn {
        app.ask(Ask {
            profile_id: profile_id.to_owned(),
            question: question.to_owned(),
            skill: None,
            references: vec![],
            voice_mode: false,
        })
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let mut snapshot = app.snapshot();
                if snapshot.active_id.is_none() {
                    let turn = snapshot.turns.pop().unwrap();
                    assert_eq!(turn.state, "complete", "status: {:?}", turn.status);
                    return turn;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("fixture turn completed")
    }

    #[test]
    fn explicit_search_route_takes_priority_and_retry_preserves_the_destination() {
        let root = tempfile::tempdir().unwrap();
        let config =
            Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
        let mut profile: Profile = serde_json::from_value(serde_json::json!({
            "name":"Fixture", "provider":"open_ai", "dialect":"responses","model":"fixture",
            "capabilities":{"hosted_search":true,"functions":true}
        }))
        .unwrap();
        profile.normalize().unwrap();
        let input = Input {
            question: "Explain this change".into(),
            attachments: vec![],
            skill: None,
            evidence: vec![],
            deferred_text: false,
            retained_excerpt: String::new(),
        };
        let app = Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap();
        let automatic = app.plan(profile.clone(), input.clone(), false, false).unwrap();
        assert_eq!(automatic.tools, [Tool::HostedSearch]);
        assert!(automatic.search_provider.is_none());

        profile.tools.search_provider = Some(SearchProvider::Exa);
        app.config
            .save_search_key(
                SearchProvider::Exa,
                Some(Secret::new("fixture-key".into())),
                true,
            )
            .unwrap();
        let view = app
            .config
            .save_profile(profile, None, false, false)
            .unwrap();
        let mut profile = app.config.profile(&view.selected_profile).unwrap();
        let frozen = app.plan(profile.clone(), input, false, false).unwrap();
        assert_eq!(frozen.tools, [Tool::SearchWeb]);
        assert_eq!(frozen.search_provider, Some(SearchProvider::Exa));
        Assistant::start(&mut app.state.lock().unwrap(), frozen, false);
        app.stop();

        profile.tools.search_provider = Some(SearchProvider::Tavily);
        app.config
            .save_profile(profile, None, false, false)
            .unwrap();
        assert_eq!(
            app.prepare_retry(false).err().unwrap().0.key,
            "error.retry_tools"
        );
        let retry = app.prepare_retry(true).unwrap();
        assert!(retry.frozen.tools.is_empty());
        assert!(retry.frozen.search_provider.is_none());
    }

    #[test]
    fn attachment_image_lookup_deduplication_and_deleted_skill_retry() {
        let root = tempfile::tempdir().unwrap();
        let config =
            Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
        let skills = Skills::new(root.path().join("skills"));
        let markdown = "---\nname: temp-skill\ndescription: Short fixture.\n---\n\nFollow steps.\n";
        skills.save(markdown, None, true).unwrap();
        let profile: Profile = serde_json::from_value(json!({
            "name":"Fixture", "provider":"open_ai", "dialect":"responses", "model":"fixture"
        }))
        .unwrap();
        let view = config
            .save_profile(profile, Some(Secret::new("k".into())), true, false)
            .unwrap();
        let app = Assistant::new(config, skills, |_| {}).unwrap();

        let first = crate::attachments::from_rgba(2, 2, vec![255; 16]).unwrap();
        let second = crate::attachments::from_rgba(2, 2, vec![128; 16]).unwrap();
        let text = crate::attachments::from_text("notes.txt", "hello".into()).unwrap();
        let snap = app.add_attachments(vec![first, second, text]).unwrap();
        assert_eq!(snap.attachments.len(), 3);
        assert_eq!(snap.attachments[0].name, "Screenshot");
        assert_eq!(snap.attachments[1].name, "Screenshot 2");
        assert_eq!(snap.attachments[2].name, "notes.txt");

        let (bytes, mime) = app.attachment_image(&snap.attachments[0].id).unwrap();
        assert_eq!(mime, "image/png");
        assert!(bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]));
        assert!(app.attachment_image(&snap.attachments[2].id).is_err());
        assert!(app.attachment_image("missing-id").is_err());

        // Transactional batch limit: adding 2 more when 3 exist fails without mutating state.
        let extra1 = crate::attachments::from_text("a.txt", "a".into()).unwrap();
        let extra2 = crate::attachments::from_text("b.txt", "b".into()).unwrap();
        assert_eq!(
            app.add_attachments(vec![extra1, extra2]).err().unwrap().0.key,
            "error.attachment_limit"
        );
        assert_eq!(app.snapshot().attachments.len(), 3);

        // Deleted skill blocks retry cleanly.
        let saved_profile = app.config.profile(&view.selected_profile).unwrap();
        let selected = app.skills.select("temp-skill", &[]).unwrap();
        let input = Input {
            question: "Run skill".into(),
            attachments: vec![],
            skill: Some(Arc::new(selected)),
            evidence: vec![],
            deferred_text: false,
            retained_excerpt: String::new(),
        };
        let frozen = app.plan(saved_profile, input, true, false).unwrap();
        Assistant::start(&mut app.state.lock().unwrap(), frozen, false);
        app.stop();
        app.skills.delete("temp-skill").unwrap();
        assert_eq!(
            app.prepare_retry(true).err().unwrap().0.key,
            "error.retry_skill_deleted"
        );
    }

    #[tokio::test]
    async fn lifecycle_broadcast_handles_fast_burst_without_lag() {
        let root = tempfile::tempdir().unwrap();
        let config =
            Config::open(root.path().join("settings.json"), Box::new(SessionVault)).unwrap();
        let app = Assistant::new(config, Skills::new(root.path().join("skills")), |_| {}).unwrap();
        let mut rx = app.subscribe_lifecycle();

        for i in 0..600usize {
            let _ = app.lifecycle.send(TurnLifecycle::Delta {
                id: "t1".into(),
                text: format!("tok{i} "),
            });
        }
        let _ = app.lifecycle.send(TurnLifecycle::Complete {
            id: "t1".into(),
            answer: "done".into(),
        });

        let mut deltas = 0usize;
        let mut saw_complete = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                TurnLifecycle::Delta { .. } => deltas += 1,
                TurnLifecycle::Complete { id, answer } => {
                    assert_eq!(id, "t1");
                    assert_eq!(answer, "done");
                    saw_complete = true;
                }
                _ => {}
            }
        }
        assert_eq!(deltas, 600);
        assert!(saw_complete);
    }
}
