use crate::{
    attachments::{Attachment, AttachmentView},
    config::{Profile, Provider, SearchProvider, Secret},
    locale::Message,
    provider::{Citation, Input, Tool},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

pub(super) const SESSION_BYTES: usize = 32 * 1024 * 1024;
pub(super) const REPLAY_BYTES: usize = 10 * 1024 * 1024;
pub(super) const REPLAY_TEXT_BYTES: usize = 192 * 1024;
pub(super) const MAX_TURNS: usize = 64;
pub(super) const MAX_QUESTION: usize = 16 * 1024;
pub(super) const MAX_ANSWER: usize = 256 * 1024;
pub(super) const ATTEMPT_TIME: Duration = Duration::from_secs(75);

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

pub(super) struct Replay {
    pub(super) input: Input,
    pub(super) after: Vec<Value>,
    pub(super) bytes: usize,
    pub(super) text_bytes: usize,
}

#[derive(Clone)]
pub(super) struct Frozen {
    pub(super) profile: Profile,
    pub(super) input: Input,
    pub(super) tools: Vec<Tool>,
    pub(super) search_provider: Option<SearchProvider>,
    pub(super) voice_mode: bool,
    pub(super) expressive_cues: bool,
}

impl Frozen {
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
