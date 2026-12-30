mod follow_ups;
mod navigation;
mod plan;
mod preflight;
mod probe;
mod runner;
#[cfg(test)]
mod tests;
mod tools;
mod types;

pub use preflight::VoicePreflight;
pub use types::{
    Ask, ChatChange, Event, MAX_QUESTION, Snapshot, Step, Turn, TurnCommand, TurnLifecycle,
};

use crate::{
    Error, Result,
    attachments::{Attachment, MAX_ATTACHMENTS, MAX_TURN_BYTES},
    commands::{CommandUsageStore, CommandView, Commands},
    config::Config,
    http::{client, safe_url},
    locale::Message,
    skills::Skills,
};
use reqwest::Client;
use std::sync::{Arc, Mutex};
use types::{State, unique_attachment_name};

pub struct Assistant {
    pub config: Config,
    pub skills: Skills,
    pub commands: Commands,
    pub command_usage: CommandUsageStore,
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
        Self::with_commands(
            config,
            skills,
            Commands::in_memory(),
            CommandUsageStore::in_memory(),
            notify,
        )
    }

    pub fn with_commands(
        config: Config,
        skills: Skills,
        commands: Commands,
        command_usage: CommandUsageStore,
        notify: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Self> {
        let (lifecycle, _) = tokio::sync::broadcast::channel(2048);
        Ok(Self {
            config,
            skills,
            commands,
            command_usage,
            client: client()?,
            state: Mutex::default(),
            notify: Box::new(notify),
            lifecycle,
        })
    }

    pub fn list_commands(&self) -> Vec<CommandView> {
        self.commands
            .list(self.config.language(), &self.command_usage)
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
        state.draft = text.chars().take(MAX_QUESTION).collect();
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
                    turn.close_steps();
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
            .and_then(|citation| safe_url(&citation.url))
            .ok_or_else(|| Error::message("error.citation_missing"))
    }

    pub async fn ask(self: &Arc<Self>, ask: Ask) -> Result<Snapshot> {
        self.ask_with_preflight(ask, None).await
    }

    pub async fn ask_with_preflight(
        self: &Arc<Self>,
        ask: Ask,
        preflight: Option<VoicePreflight>,
    ) -> Result<Snapshot> {
        let app = self.clone();
        let job = tokio::task::spawn_blocking(move || app.prepare(ask))
            .await
            .map_err(|_| Error::message("error.turn_prepare"))??;
        let preflight = preflight.filter(|pending| pending.matches(self, &job));
        Ok(self.launch(job, preflight))
    }

    pub async fn retry(self: &Arc<Self>, without_search: bool) -> Result<Snapshot> {
        let app = self.clone();
        let job = tokio::task::spawn_blocking(move || app.prepare_retry(without_search))
            .await
            .map_err(|_| Error::message("error.retry_prepare"))??;
        Ok(self.launch(job, None))
    }

    pub async fn regenerate(self: &Arc<Self>, id: String) -> Result<Snapshot> {
        let app = self.clone();
        let job = tokio::task::spawn_blocking(move || app.prepare_regeneration(&id))
            .await
            .map_err(|_| Error::message("error.retry_prepare"))??;
        Ok(self.launch(job, None))
    }
}
