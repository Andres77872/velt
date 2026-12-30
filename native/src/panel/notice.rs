use super::*;
use velt_core::{
    commands::{ParsedInput, parse_invocation},
    locale::Message,
};

pub(super) struct Notice {
    pub text: String,
    pub action: Option<Recovery>,
    pub failed: bool,
}

pub(super) enum Recovery {
    Voice,
    Vision(Request),
    PreviousChat,
}

impl From<String> for Notice {
    fn from(text: String) -> Self {
        Self {
            text,
            action: None,
            failed: false,
        }
    }
}

impl From<&str> for Notice {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl Notice {
    pub fn error(message: &Message, language: Language) -> Self {
        let action = match message.key {
            "error.fish_key_missing"
            | "error.mic_permission"
            | "error.mic_missing"
            | "error.audio_device"
            | "error.audio_unavailable"
            | "error.voice_id_invalid"
            | "error.voice_not_found" => Some(Recovery::Voice),
            _ => None,
        };
        Self {
            text: message.render(language),
            action,
            failed: true,
        }
    }

    pub fn request_error(message: &Message, language: Language, request: Request) -> Self {
        let mut notice = Self::error(message, language);
        if message.key == "error.vision_required" {
            notice.action = Some(Recovery::Vision(request));
        }
        notice
    }
}

impl Panel {
    pub(super) fn recover_notice(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.notice.take().and_then(|n| n.action) else {
            return;
        };
        let request = match action {
            Recovery::Vision(request) => request,
            Recovery::Voice => return self.settings_tab(Tab::Voice, w, cx),
            Recovery::PreviousChat => return self.review_previous(w, cx),
        };
        // Commands can use a pinned connection. A retry belongs to the
        // original turn even if the draft was subsequently edited.
        let id = match &request {
            Request::Ask => {
                if !self.can_send(cx) || !self.session.attachments.iter().any(|a| a.kind == "image")
                {
                    return;
                }
                match parse_invocation(&self.text(cx), &self.commands) {
                    ParsedInput::Command { command, .. } => command.profile_id,
                    ParsedInput::Literal(_) => None,
                }
                .or_else(|| Some(self.settings.selected_profile.clone()))
            }
            Request::Retry(_) => self.session.turns.last().map(|t| t.profile_id.clone()),
            Request::Regenerate(id) => self
                .session
                .turns
                .iter()
                .find(|t| &t.id == id)
                .map(|t| t.profile_id.clone()),
        };
        let Some(view) = self
            .settings
            .profiles
            .iter()
            .find(|p| Some(&p.profile.id) == id.as_ref())
        else {
            self.settings_tab(Tab::Connections, w, cx);
            return;
        };
        let mut profile = view.profile.clone();
        profile.capabilities.vision = true;
        match self
            .engine
            .assistant
            .config
            .save_profile(profile, None, false, false)
        {
            Ok(settings) => {
                self.settings = settings;
                self.request(request, w, cx);
            }
            Err(e) => self.notice = Some(Notice::error(&e.0, self.settings.language)),
        }
        cx.notify();
    }
}
