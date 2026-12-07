use super::{
    Assistant,
    tools::{SearchArgs, read_attachment, validate_call},
    types::{
        ATTEMPT_TIME, Event, Job, MAX_ANSWER, REPLAY_BYTES, REPLAY_TEXT_BYTES, Replay,
        SESSION_BYTES, Snapshot, State, TurnLifecycle, secret_str,
    },
};
use crate::{
    Error, Result,
    attachments::Content,
    config::{Profile, Provider, SearchProvider, Secret},
    locale::Message,
    provider::{self, Evidence, Input, Reply, Signal, Tool, ToolChoice, evidence_json},
    search,
    util::prefix,
};
use serde_json::Value;
use std::sync::Arc;

impl Assistant {
    pub(super) fn launch(self: &Arc<Self>, job: Job) -> Snapshot {
        let snapshot = self.snapshot();
        let _ = self.lifecycle.send(TurnLifecycle::Started {
            id: job.id.clone(),
            voice_mode: job.frozen.voice_mode,
        });
        let app = self.clone();
        tokio::spawn(async move {
            let work = tokio::time::timeout(ATTEMPT_TIME, async {
                let key = app.inference_key(&job.frozen.profile).await?;
                let done = app.work(&job, secret_str(&key)).await?;
                Ok::<_, Error>((done, key))
            });
            let result = tokio::select! {
                _ = job.token.cancelled() => return,
                result = work => result.unwrap_or_else(|_| Err(Error::message("error.turn_timeout"))),
            };
            let (result, key) = match result {
                Ok((done, key)) => (Ok(done), key),
                Err(error) => (Err(error), None),
            };
            // Follow-up suggestions are opt-in, skipped for spoken and one-shot command turns,
            // and never hold up the answer: they run on their own task after the turn is complete.
            let follow_up_answer = match &result {
                Ok((reply, _))
                    if !job.frozen.voice_mode
                        && !job.frozen.skip_follow_ups
                        && app.config.follow_ups() =>
                {
                    Some(prefix(&reply.text, MAX_ANSWER).to_owned())
                }
                _ => None,
            };
            app.finish(&job.id, job.frozen.skip_history_commit, result);
            if let Some(answer) = follow_up_answer {
                tokio::spawn(app.suggest_follow_ups(
                    job.id,
                    job.frozen.profile,
                    key,
                    job.frozen.input.question,
                    answer,
                ));
            }
        });
        snapshot
    }

    async fn inference_key(self: &Arc<Self>, profile: &Profile) -> Result<Option<Secret>> {
        let app = self.clone();
        let profile = profile.clone();
        tokio::task::spawn_blocking(move || app.config.inference_key(&profile))
            .await
            .map_err(|_| Error::message("error.credential_access"))?
    }

    async fn work(self: &Arc<Self>, job: &Job, key: Option<&str>) -> Result<(Reply, Replay)> {
        let mut input = job.frozen.input.clone();
        let history = if job.frozen.isolated {
            &[][..]
        } else {
            self.history_for(job, &input)?
        };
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
                key,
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
                        let (name, excerpt) = read_attachment(&input, call)?;
                        self.step(
                            &job.id,
                            "read_attachment",
                            Message::new("steps.read_attachment").with("name", name),
                            None,
                        );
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
                        let count = input.evidence.len();
                        self.step(
                            &job.id,
                            "read_sources",
                            Message::new(if count == 1 {
                                "steps.read_sources_one"
                            } else {
                                "steps.read_sources_many"
                            })
                            .with("count", count),
                            None,
                        );
                        evidence_json(&input.evidence)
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
                    key,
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
        self.progress(
            id,
            Message::new("turn.search_external").with("provider", provider.name()),
            "search_external",
            Message::new("steps.searched_with").with("provider", provider.name()),
            search::validate_query(query).ok(),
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
        self.progress(
            &job.id,
            Message::new("turn.waiting"),
            "waiting",
            Message::new("steps.model_responded"),
            None,
        );
        // The first text of an attempt, or the first after a hosted search, opens a step.
        let mut writing = false;
        let reply = provider::infer_with_options(
            &self.client,
            profile,
            key,
            messages,
            tools,
            choice,
            job.frozen.voice_mode,
            job.frozen.expressive_cues,
            job.frozen.command_system.as_deref(),
            |signal| match signal {
                Signal::Text(text) => {
                    if !writing && !text.is_empty() {
                        writing = true;
                        self.step(&job.id, "writing", Message::new("steps.wrote"), None);
                    }
                    self.delta(&job.id, text)
                }
                Signal::Searching => {
                    writing = false;
                    let _ = self.lifecycle.send(TurnLifecycle::ToolStarted {
                        id: job.id.clone(),
                    });
                    self.progress(
                        &job.id,
                        Message::new("turn.search_web"),
                        "search_web",
                        Message::new("steps.searched"),
                        None,
                    );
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
            self.progress(
                &job.id,
                Message::new("turn.retry_empty"),
                "retry_empty",
                Message::new("steps.retried"),
                None,
            );
            let mut fallback = profile.clone();
            fallback.stream = false;
            return provider::infer_with_options(
                &self.client,
                &fallback,
                key,
                messages,
                tools,
                choice,
                job.frozen.voice_mode,
                job.frozen.expressive_cues,
                job.frozen.command_system.as_deref(),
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

    /// Sets the live status and opens the matching step in one snapshot.
    fn progress(
        &self,
        id: &str,
        status: Message,
        key: &'static str,
        label: Message,
        detail: Option<String>,
    ) {
        self.update(id, |state| {
            let turn = state.turns.last_mut().unwrap();
            turn.status = Some(status);
            turn.open_step(key, label, detail);
        });
    }

    fn step(&self, id: &str, key: &'static str, label: Message, detail: Option<String>) {
        self.update(id, |state| {
            state
                .turns
                .last_mut()
                .unwrap()
                .open_step(key, label, detail)
        });
    }

    fn reset_answer(&self, id: &str) {
        let _ = self
            .lifecycle
            .send(TurnLifecycle::AnswerReset { id: id.to_owned() });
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

    fn finish(&self, id: &str, skip_history_commit: bool, result: Result<(Reply, Replay)>) {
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
            turn.close_steps();
            match result {
                Ok((reply, replay)) => {
                    turn.state = "complete";
                    turn.status = None;
                    turn.answer = prefix(&reply.text, MAX_ANSWER).to_owned();
                    turn.citations = reply.citations;
                    if !skip_history_commit {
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
