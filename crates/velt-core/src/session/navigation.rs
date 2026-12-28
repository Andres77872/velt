use super::{
    Assistant,
    types::{ChatChange, MAX_QUESTION, PreviousChat, SESSION_BYTES, Snapshot, State},
};
use crate::{Error, Result};
use std::path::Path;

impl Assistant {
    /// Review the saved destination against current settings before offering
    /// Restore. Only expose the original model, never a previous endpoint or key.
    /// The actual switch checks the route again under the configuration lock.
    pub fn previous_chat_mismatch(&self) -> Option<String> {
        let current = self.state.lock().unwrap();
        let prior = current.previous.as_ref()?.selected.as_ref()?;
        match self.config.profile(&prior.id) {
            Ok(profile) if prior.same_route(&profile) => None,
            _ => Some(prior.model.clone()),
        }
    }

    /// Deliberately export only the chosen exchange. In particular, do not use
    /// Frozen, which contains the actual prompt, pasted text and tool inputs.
    pub fn exchange_markdown(&self, id: &str) -> Result<String> {
        let language = self.config.language();
        let state = self.state.lock().unwrap();
        let turn = state
            .turns
            .iter()
            .find(|turn| turn.id == id && turn.state != "running" && !turn.answer.is_empty())
            .ok_or_else(|| Error::message("error.export_turn"))?;
        let question = turn.question.replace('\n', "\n> ");
        Ok(format!(
            "# Velt\n\n## {}\n\n> {question}\n\n## {}\n\n{}\n",
            language.text("app.question"),
            language.text("app.answer"),
            turn.answer.trim_end()
        ))
    }

    pub fn export_exchange(&self, id: &str, path: &Path) -> Result<()> {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            return Err(Error::message("error.export_md"));
        }
        let text = self.exchange_markdown(id)?;
        crate::util::atomic_write(path, text.as_bytes())
            .map_err(|_| Error::message("error.export_finish"))
    }

    /// Keep one local return path. Loading a draft never prepares a request. A fresh
    /// chat gets no replay history, tool evidence, retry payload or provider route.
    pub fn change_chat(&self, change: ChatChange, draft: String) -> Result<Snapshot> {
        if draft.chars().count() > MAX_QUESTION {
            return Err(Error::message("error.question_size"));
        }
        let mut current = self.state.lock().unwrap();
        if current.active.is_some() {
            return Err(Error::message("error.turn_active"));
        }
        let selected = self.config.selected_profile();
        let sequence = current.sequence + 1;
        let mut destination = State::default();
        let remember = match change {
            ChatChange::Forget => {
                current.previous = None;
                current.sequence = sequence;
                return Ok(current.snapshot());
            }
            ChatChange::Switch { profile_id } => {
                // Persist first. A failed write must leave the entire session intact.
                self.config.select_profile(&profile_id)?;
                if current.turns.is_empty() {
                    current.sequence = sequence;
                    current.draft = draft;
                    return Ok(current.snapshot());
                }
                destination.draft.clone_from(&draft);
                destination.attachments.clone_from(&current.attachments);
                true
            }
            ChatChange::New => true,
            ChatChange::Restore { keep_current } => {
                let prior = current
                    .previous
                    .as_ref()
                    .ok_or_else(|| Error::message("error.no_previous_chat"))?;
                if let Some(profile) = prior.selected.as_ref() {
                    self.config
                        .select_chat_profile(&profile.id, Some(profile))?;
                }
                destination = *current.previous.take().unwrap().state;
                keep_current
            }
        };
        destination.sequence = sequence;
        if remember {
            current.draft = draft;
            current.previous = None;
            destination.previous = Some(PreviousChat {
                selected,
                state: Box::new(std::mem::take(&mut *current)),
            });
        }
        *current = destination;
        Ok(current.snapshot())
    }
}

impl State {
    /// Both chats share the normal replay budget. Keep visible text and evict old
    /// provider context from the inactive chat before trimming the active one.
    pub(super) fn trim_history(&mut self) {
        let bytes = |chat: &State| chat.history.iter().map(|r| r.bytes).sum::<usize>();
        let mut total = bytes(self);
        if let Some(old) = &mut self.previous {
            total += bytes(&old.state);
            old.state.trim_to_budget(&mut total);
        }
        self.trim_to_budget(&mut total);
    }

    fn trim_to_budget(&mut self, total: &mut usize) {
        if *total <= SESSION_BYTES {
            return;
        }
        let mut remove = 0;
        for replay in &self.history {
            if *total <= SESSION_BYTES {
                break;
            }
            *total -= replay.bytes;
            remove += 1;
        }
        if remove > 0 {
            self.history.drain(..remove);
            self.context_trimmed = true;
        }
    }
}
