use super::{
    Assistant,
    types::{Frozen, Job, MAX_QUESTION, MAX_TURNS, now_ms, secret_str},
};
use crate::{
    Result,
    config::Secret,
    provider::{self, Input, Tool, ToolChoice},
};
use std::sync::{Arc, Weak};
use tokio::task::JoinHandle;

/// At most one provisional HTTP request belongs to the caller. Dropping it
/// cancels the send or drops an unread response, including a streaming body.
pub struct VoicePreflight {
    owner: Weak<Assistant>,
    sequence: u64,
    plan: Arc<Frozen>,
    task: JoinHandle<Option<PendingResponse>>,
}

struct PendingResponse {
    key: Option<Secret>,
    requested_ms: u64,
    response: Result<reqwest::Response>,
}

impl Drop for VoicePreflight {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl VoicePreflight {
    /// Normal turn preparation is the only writer. Starting the confirmed turn
    /// advances the revision once. Any other edit invalidates the old context.
    pub(super) fn matches(&self, app: &Arc<Assistant>, job: &Job) -> bool {
        let confirmed = &job.frozen;
        self.owner.ptr_eq(&Arc::downgrade(app))
            && confirmed.voice_mode
            && confirmed.input.skill.is_none()
            && confirmed.attachment_names.is_empty()
            && confirmed.input.question == self.plan.input.question
            && confirmed.profile == self.plan.profile
            && confirmed.tools == self.plan.tools
            && confirmed.search_provider == self.plan.search_provider
            && confirmed.expressive_cues == self.plan.expressive_cues
            && app.state.lock().unwrap().sequence == self.sequence + 1
    }

    pub(super) async fn response(
        mut self,
        key: Option<&str>,
    ) -> Option<(u64, Result<reqwest::Response>)> {
        let pending = (&mut self.task).await.ok()??;
        // Session-only keys can change without changing the saved profile.
        // Preserve actual HTTP errors (including 429) instead of resending.
        (secret_str(&pending.key) == key).then_some((pending.requested_ms, pending.response))
    }
}

impl Assistant {
    /// Fish's eager_end_of_turn can be revoked. Keep everything before the
    /// commit read-only locally, including history, attachments and lifecycle.
    pub fn preflight_voice(
        self: &Arc<Self>,
        profile_id: &str,
        text: &str,
    ) -> Option<VoicePreflight> {
        let question = text.trim();
        if question.is_empty() || question.chars().count() > MAX_QUESTION {
            return None;
        }
        let profile = self.config.profile(profile_id).ok()?;
        let (sequence, history) = {
            let state = self.state.try_lock().ok()?;
            if state.active.is_some()
                || !state.attachments.is_empty()
                || state.turns.len() >= MAX_TURNS
                || state
                    .route
                    .as_ref()
                    .is_some_and(|p| !p.same_route(&profile))
            {
                return None;
            }
            (state.sequence, state.history.clone())
        };
        let input = Input {
            question: question.to_owned(),
            attachments: vec![],
            skill: None,
            evidence: vec![],
        };
        let plan = Arc::new(self.plan(profile, input, false, true).ok()?);
        // Hosted tools can run on the provider before we read the first byte.
        // Local tools are dispatched only by the confirmed turn's runner.
        if plan.tools.contains(&Tool::HostedSearch) {
            return None;
        }
        let app = self.clone();
        let pending = plan.clone();
        let task = tokio::spawn(async move {
            let key = app.inference_key(&pending.profile).await.ok()?;
            let (_, messages, _, _) = Self::initial_context(&pending, &history, "");
            let body = provider::body_with_voice(
                &pending.profile,
                &messages,
                &pending.tools,
                ToolChoice::Auto,
                true,
                pending.expressive_cues,
            );
            let requested_ms = now_ms();
            let response =
                provider::open_inference(&app.client, &pending.profile, secret_str(&key), &body)
                    .await;
            Some(PendingResponse {
                key,
                requested_ms,
                response,
            })
        });
        Some(VoicePreflight {
            owner: Arc::downgrade(self),
            sequence,
            plan,
            task,
        })
    }
}
