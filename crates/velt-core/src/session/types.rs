use crate::{
    attachments::{Attachment, AttachmentView, MAX_ATTACHMENTS, MAX_TEXT_BYTES},
    config::{Profile, Provider, SearchProvider, Secret},
    locale::Message,
    provider::{self, Citation, Input, Tool},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio_util::sync::CancellationToken;

pub(super) const SESSION_BYTES: usize = 32 * 1024 * 1024;
pub(super) const REPLAY_BYTES: usize = 10 * 1024 * 1024;
/// Text sent by the person that a request can carry, from this question and earlier ones: typed, pasted
/// and read from files. A question with every attachment at its limit stays for the ones that follow.
pub(super) const REPLAY_SENT_BYTES: usize = MAX_ATTACHMENTS * MAX_TEXT_BYTES + 64 * 1024;
/// The rest of the text of a request: answers, skills and web evidence.
pub(super) const REPLAY_TEXT_BYTES: usize = 192 * 1024;
pub(super) const MAX_TURNS: usize = 64;
/// Characters, like the `maxlength` of the question field, which counts UTF-16 units: whatever fits
/// there fits here. Pasted text travels as an attachment and has its own limit.
pub(super) const MAX_QUESTION: usize = 16_000;
pub(super) const MAX_ANSWER: usize = 256 * 1024;
pub(super) const ATTEMPT_TIME: Duration = Duration::from_secs(75);
pub(super) const FOLLOW_UP_TIME: Duration = Duration::from_secs(15);
pub(super) const MAX_STEPS: usize = 12;
/// Room kept below `MAX_STEPS` for the steps that close a turn: once a turn has this few
/// slots left, a repeated search or source step updates its earlier entry instead.
const STEP_HEADROOM: usize = 4;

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
    /// Length of the user's spoken utterance, when the question came from a voice call.
    #[serde(default)]
    pub spoken_ms: Option<u64>,
}

#[derive(Clone, Debug)]
pub enum TurnLifecycle {
    Started {
        id: String,
        voice_mode: bool,
    },
    Delta {
        id: String,
        text: String,
    },
    ToolStarted {
        id: String,
    },
    AnswerReset {
        id: String,
    },
    Complete {
        id: String,
        answer: String,
        end_call: bool,
    },
    Stopped {
        id: String,
    },
    Failed {
        id: String,
        status: Message,
    },
}

/// One entry in a turn's progress list. Times are Unix epoch milliseconds; `ended_ms` is
/// `None` while the step is still running.
#[derive(Clone, Serialize)]
pub struct Step {
    pub key: String,
    pub label: Message,
    pub detail: Option<String>,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TurnCommand {
    pub id: String,
    pub slug: String,
    pub icon: String,
    pub isolated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Turn {
    pub id: String,
    pub alternative: bool,
    /// The connection a retry will use. An isolated command can override the chat route.
    pub profile_id: String,
    pub question: String,
    pub answer: String,
    pub citations: Vec<Citation>,
    pub attachments: Vec<String>,
    pub skill: Option<String>,
    pub skill_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<TurnCommand>,
    pub state: &'static str,
    pub status: Option<Message>,
    pub search_service: Option<&'static str>,
    pub steps: Vec<Step>,
    pub follow_ups: Vec<String>,
    pub voice_mode: bool,
    /// Retained for call recovery if lifecycle events lag. Never replay a control action.
    #[serde(skip)]
    pub end_call: bool,
    pub spoken_ms: Option<u64>,
}

impl Turn {
    /// Closes the running step and opens a new one. A step that is still running under the
    /// same key is refreshed instead of repeated, and near the cap a repeated search or source
    /// step moves its earlier entry to the end with the latest label and detail.
    pub(super) fn open_step(&mut self, key: &'static str, label: Message, detail: Option<String>) {
        if let Some(last) = self.steps.last_mut()
            && last.ended_ms.is_none()
            && last.key == key
        {
            last.label = label;
            if detail.is_some() {
                last.detail = detail;
            }
            return;
        }
        let now = now_ms();
        self.close_steps_at(now);
        let repeatable = matches!(key, "search_web" | "search_external" | "read_sources");
        let near_cap = self.steps.len() + STEP_HEADROOM >= MAX_STEPS;
        if ((near_cap && repeatable) || self.steps.len() >= MAX_STEPS)
            && let Some(index) = self.steps.iter().rposition(|step| step.key == key)
        {
            let mut step = self.steps.remove(index);
            step.label = label;
            step.detail = detail.or(step.detail);
            step.started_ms = now;
            step.ended_ms = None;
            self.steps.push(step);
            return;
        }
        if self.steps.len() >= MAX_STEPS {
            // Make room by dropping the oldest step whose key comes up again later.
            let index = (0..self.steps.len())
                .find(|&index| {
                    let key = &self.steps[index].key;
                    self.steps[index + 1..]
                        .iter()
                        .any(|later| &later.key == key)
                })
                .unwrap_or(self.steps.len() - 1);
            self.steps.remove(index);
        }
        self.steps.push(Step {
            key: key.to_owned(),
            label,
            detail,
            started_ms: now,
            ended_ms: None,
        });
    }

    pub(super) fn close_steps(&mut self) {
        self.close_steps_at(now_ms());
    }

    fn close_steps_at(&mut self, now: u64) {
        for step in &mut self.steps {
            if step.ended_ms.is_none() {
                step.ended_ms = Some(now.max(step.started_ms));
            }
        }
    }
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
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
    pub previous_chat: Option<PreviousChatView>,
}

/// The archived chat stays in Rust. Only its destination and size are needed for review.
#[derive(Clone, Serialize)]
pub struct PreviousChatView {
    pub profile_id: Option<String>,
    pub turn_count: usize,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatChange {
    Switch { profile_id: String },
    New,
    Restore { keep_current: bool },
    Forget,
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

/// What a request opens with. The turns that follow never change and none is skipped, so two requests that
/// open the same way say the same up to any turn that both carry.
#[derive(PartialEq)]
pub(super) struct Opening {
    pub(super) instructions: String,
    pub(super) tools: Vec<Tool>,
    /// The turn it starts at: the oldest ones are left out when they don't fit.
    pub(super) first_turn: String,
}

pub(super) struct Replay {
    pub(super) id: String,
    /// What the answer was written with.
    pub(super) opening: Opening,
    pub(super) input: Input,
    pub(super) after: Vec<Value>,
    pub(super) bytes: usize,
    pub(super) sent_bytes: usize,
    pub(super) text_bytes: usize,
}

#[derive(Clone)]
pub(super) struct Frozen {
    pub(super) profile: Profile,
    pub(super) input: Input,
    pub(super) display_question: String,
    /// Names shown with the turn. `input` no longer lists pasted text, which joined the question.
    pub(super) attachment_names: Vec<String>,
    pub(super) tools: Vec<Tool>,
    pub(super) search_provider: Option<SearchProvider>,
    pub(super) voice_mode: bool,
    pub(super) expressive_cues: bool,
    pub(super) spoken_ms: Option<u64>,
    pub(super) command: Option<TurnCommand>,
    /// What the command works on, pasted text included, for a retry to render it again.
    pub(super) command_argument: String,
    pub(super) command_system: Option<String>,
    pub(super) isolated: bool,
    pub(super) skip_follow_ups: bool,
    pub(super) skip_history_commit: bool,
    /// Exclude the answer being regenerated from this request. Only a successful
    /// replacement may supersede it in the provider's replay history.
    pub(super) regenerates: Option<String>,
}

impl Frozen {
    /// A command brings its own instructions.
    pub(super) fn instructions(&self) -> String {
        match &self.command_system {
            Some(system) => system.clone(),
            None => provider::instructions(self.voice_mode, self.expressive_cues),
        }
    }

    pub(super) fn search_service(&self) -> Option<&'static str> {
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

pub(super) struct Job {
    pub(super) id: String,
    pub(super) frozen: Frozen,
    pub(super) token: CancellationToken,
    pub(super) history: Vec<Arc<Replay>>,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) sequence: u64,
    pub(super) draft: String,
    pub(super) route: Option<Profile>,
    pub(super) attachments: Vec<Arc<Attachment>>,
    pub(super) turns: Vec<Turn>,
    pub(super) history: Vec<Arc<Replay>>,
    pub(super) active: Option<(String, CancellationToken)>,
    pub(super) last: Option<Frozen>,
    pub(super) context_trimmed: bool,
    pub(super) previous: Option<PreviousChat>,
}

pub(super) struct PreviousChat {
    pub(super) selected: Option<Profile>,
    /// The previous pointer is always detached before moving a state here.
    pub(super) state: Box<State>,
}

impl State {
    pub(super) fn snapshot(&self) -> Snapshot {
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
            previous_chat: self.previous.as_ref().map(|old| PreviousChatView {
                profile_id: old.selected.as_ref().map(|profile| profile.id.clone()),
                turn_count: old.state.turns.len(),
            }),
        }
    }

    pub(super) fn matches(&self, id: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|(current, _)| current == id)
    }
}

pub(super) fn secret_str(key: &Option<Secret>) -> Option<&str> {
    key.as_deref().map(String::as_str)
}

pub(super) fn unique_attachment_name(existing: &[Arc<Attachment>], base: &str) -> String {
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
