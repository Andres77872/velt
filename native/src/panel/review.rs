//! User decisions that must happen before sending, replacing or exporting content.
use super::*;
use std::ops::Range;
use velt_core::{
    config::{Profile, Provider},
    session::{MAX_QUESTION, Turn},
};

#[derive(Clone)]
pub(super) struct Editor {
    skill: Option<String>,
    references: Vec<String>,
    selection: Range<usize>,
    offset: Point<Pixels>,
}

// A new Wayland surface must restore the same editor as the previous surface.
#[derive(Default)]
pub(crate) struct Editors {
    pub(super) recent_skill: Option<String>,
    current: Option<Editor>,
    previous: Option<Editor>,
}

#[derive(Clone)]
enum Action {
    New,
    Clear,
    Restore(bool),
    Forget,
    Switch(String),
    Connection(String),
    Edit(String),
    Regenerate(String),
    Save(String),
    SaveForm(Destination),
    DiscardForm(Destination),
}

type Choice = (&'static str, Action);

pub(super) struct Review {
    title: &'static str,
    details: String,
    preview: Option<String>,
    primary: Choice,
    discard: Option<Choice>,
}

impl Review {
    /// Exported Markdown needs a wider measure than a short question.
    pub(super) fn wide(&self) -> bool {
        self.preview.is_some()
    }
}

fn destination(profile: &Profile) -> String {
    let service = match profile.provider {
        Provider::OpenAi => "OpenAI",
        Provider::Anthropic => "Anthropic",
        Provider::OpenRouter => "OpenRouter",
        Provider::Compatible => &profile.base_url,
    };
    let mut parts = vec![profile.name.as_str(), service, &profile.model];
    parts.dedup();
    parts.join(" · ")
}

impl Panel {
    fn editor(&self, cx: &App) -> Editor {
        Editor {
            skill: self.skill.clone(),
            references: self.references.clone(),
            selection: self.input.read(cx).selected_range(),
            offset: self.scroll.offset(),
        }
    }

    fn apply_editor(&mut self, editor: Editor, cx: &mut Context<Self>) -> bool {
        let skill = self
            .skills
            .iter()
            .find(|s| s.enabled && Some(&s.name) == editor.skill.as_ref());
        self.skill = skill.map(|s| s.name.clone());
        self.references = editor
            .references
            .iter()
            .filter(|name| skill.is_some_and(|s| s.references.contains(name)))
            .cloned()
            .collect();
        self.input.update(cx, |field, cx| {
            if field.value().get(editor.selection.clone()).is_some() {
                field.set_selected_range(editor.selection, cx);
            }
        });
        self.scroll.set_offset(editor.offset);
        self.skill != editor.skill || self.references.len() != editor.references.len()
    }

    pub(super) fn remember_editor(&self, cx: &App) {
        self.engine.editors.borrow_mut().current = Some(self.editor(cx));
    }

    pub(super) fn restore_editor(&mut self, cx: &mut Context<Self>) {
        let saved = self.engine.editors.borrow_mut().current.take();
        if let Some(editor) = saved {
            self.apply_editor(editor, cx);
        } else {
            self.scroll.scroll_to_bottom();
        }
    }

    fn has_work(&self, cx: &App) -> bool {
        !self.session.turns.is_empty()
            || !self.text(cx).is_empty()
            || !self.session.attachments.is_empty()
            || self.skill.is_some()
    }

    fn chat_busy(&self) -> bool {
        self.busy
            || self.pending
            || self.speech.capturing()
            || matches!(self.voice.mode, VoiceMode::Call | VoiceMode::Dictation)
    }

    fn review_action(&mut self, review: Review, w: &mut Window, cx: &mut Context<Self>) {
        self.expand(w, cx);
        self.menu = None;
        self.reading = false;
        self.notice = None;
        self.review = Some(review);
        self.dialog_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn review_settings(
        &mut self,
        to: Destination,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.capture = None;
        self.review = Some(Review {
            title: "app.discard_title",
            details: self.t("app.discard_detail").into(),
            preview: None,
            primary: ("app.save", Action::SaveForm(to.clone())),
            discard: Some(("app.discard_changes", Action::DiscardForm(to))),
        });
        self.dialog_focus.focus(w, cx);
        cx.notify();
    }

    /// Return the keyboard to what was in use behind the dialog.
    pub(super) fn close_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.review = None;
        if self.form.is_some() {
            self.feed_focus.focus(w, cx);
        } else {
            self.focus(w, cx);
        }
        cx.notify();
    }

    fn decide(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.close_review(w, cx);
        self.apply_action(action, w, cx);
    }

    /// Enter accepts the highlighted choice while no other button has the focus.
    /// Deleting always needs its own button.
    pub(super) fn confirm_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = &self.review
            && !matches!(review.primary.1, Action::Forget)
        {
            let action = review.primary.1.clone();
            self.decide(action, w, cx);
        }
    }

    pub(super) fn review_view(&self, review: &Review, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let cancel = self.t(if self.form.is_some() {
            "app.keep_editing"
        } else {
            "app.cancel"
        });
        column()
            .w_full()
            .min_h_0()
            .child(
                column()
                    .id("review-content")
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(20.))
                    .pt(px(18.))
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.t(review.title)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(14.))
                            .text_color(p.muted)
                            .child(review.details.clone()),
                    )
                    .when_some(review.preview.clone(), |v, markdown| {
                        v.child(
                            div()
                                .id("review-preview")
                                .mt(px(6.))
                                .max_h(px(230.))
                                .overflow_y_scroll()
                                .bg(p.surface)
                                .border_1()
                                .border_color(p.border)
                                .rounded(px(8.))
                                .p(px(12.))
                                .flex_shrink_0()
                                .font_family("Geist Mono")
                                .text_size(px(12.))
                                .child(markdown),
                        )
                    }),
            )
            .child(
                row()
                    .flex_shrink_0()
                    .flex_wrap()
                    .justify_end()
                    .px(px(16.))
                    .pt(px(16.))
                    .pb(px(16.))
                    .gap(px(8.))
                    .when_some(review.discard.as_ref(), |row, item| {
                        let action = item.1.clone();
                        row.child(
                            p.labelled("discard", self.t(item.0))
                                .ml(px(-6.))
                                .text_color(p.bad)
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.decide(action.clone(), w, cx)
                                })),
                        )
                        .child(div().flex_1())
                    })
                    .child(
                        p.labelled("review-cancel", cancel)
                            .px(px(12.))
                            .bg(p.raised)
                            .text_color(p.text)
                            .on_click(cx.listener(|this, _, w, cx| this.close_review(w, cx))),
                    )
                    .child({
                        let (label, action) = review.primary.clone();
                        let label = self.t(label);
                        if matches!(action, Action::Forget) {
                            p.filled("review-confirm", label, p.bad).child(label)
                        } else {
                            p.primary("review-confirm", label)
                        }
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.decide(action.clone(), w, cx)),
                        )
                    }),
            )
    }

    fn apply_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::SaveForm(to) => self.save_before_leaving(to, w, cx),
            Action::DiscardForm(to) => self.finish_navigation(to, w, cx),
            Action::New => self.change_chat(ChatChange::New, w, cx),
            Action::Clear => {
                if self.chat_busy() {
                    return;
                }
                self.engine.audio.on_new_chat(&self.engine.host);
                let session = self.engine.assistant.new_chat();
                *self.engine.editors.borrow_mut() = Editors::default();
                self.accept_change(Ok(session), w, cx);
            }
            Action::Restore(keep_current) => {
                self.change_chat(ChatChange::Restore { keep_current }, w, cx)
            }
            Action::Forget => self.change_chat(ChatChange::Forget, w, cx),
            Action::Switch(profile_id) => {
                self.change_chat(ChatChange::Switch { profile_id }, w, cx)
            }
            Action::Connection(id) => self.recover_connection(&id, w, cx),
            Action::Edit(id) => self.append_question(&id, w, cx),
            Action::Regenerate(id) => self.request(Request::Regenerate(id), w, cx),
            Action::Save(id) => self.save_exchange(id, w, cx),
        }
    }

    pub(super) fn review_new(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat_busy() || !self.has_work(cx) {
            return;
        }
        let previous = self.session.previous_chat.is_some();
        // Previous chat undoes this, so a question here would only add a step.
        if !previous && self.session.active_id.is_none() {
            self.change_chat(ChatChange::New, w, cx);
            return;
        }
        let mut details = self.t("chat.start_detail").to_owned();
        if previous {
            details.push('\n');
            details.push_str(self.t("chat.replace"));
        }
        self.review_action(
            Review {
                title: "app.new_chat_title",
                details,
                preview: None,
                primary: ("app.new_chat", Action::New),
                discard: Some((
                    if previous {
                        "chat.clear"
                    } else {
                        "chat.clear_single"
                    },
                    Action::Clear,
                )),
            },
            w,
            cx,
        );
    }

    pub(super) fn review_previous(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat_busy() || self.session.active_id.is_some() {
            return;
        }
        let Some(past) = &self.session.previous_chat else {
            return;
        };
        let profile = self
            .settings
            .profiles
            .iter()
            .find(|p| Some(&p.profile.id) == past.profile_id.as_ref());
        let forget = ("chat.forget", Action::Forget);
        let (title, details, primary, discard) =
            if let Some(model) = self.engine.assistant.previous_chat_mismatch() {
                if let Some(profile) = profile {
                    (
                        "chat.route_changed",
                        self.t("chat.route_detail").replace("{model}", &model),
                        (
                            "app.edit_connection",
                            Action::Connection(profile.profile.id.clone()),
                        ),
                        Some(forget),
                    )
                } else {
                    (
                        "chat.unknown",
                        self.t("chat.removed").replace("{model}", &model),
                        forget,
                        None,
                    )
                }
            } else {
                let keep = self.has_work(cx);
                let details = [
                    profile.map(|p| destination(&p.profile)).unwrap_or_default(),
                    self.t("chat.saved_turns")
                        .replace("{count}", &past.turn_count.to_string()),
                    self.t(if keep {
                        "chat.return_detail"
                    } else {
                        "chat.restore_only"
                    })
                    .into(),
                ]
                .join("\n");
                (
                    "chat.return_title",
                    details,
                    ("chat.return", Action::Restore(keep)),
                    Some(forget),
                )
            };
        self.review_action(
            Review {
                title,
                details,
                preview: None,
                primary,
                discard,
            },
            w,
            cx,
        );
    }

    pub(super) fn review_switch(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        use velt_core::{
            commands::{ParsedInput, parse_invocation},
            config::Auth,
        };
        if self.chat_busy() || self.session.active_id.is_some() {
            return;
        }
        if !self.has_work(cx) {
            self.change_chat(ChatChange::Switch { profile_id: id }, w, cx);
            return;
        }
        let Some(candidate) = self.settings.profiles.iter().find(|p| p.profile.id == id) else {
            return;
        };
        let mut notes = vec![
            self.t("chat.target")
                .replace("{target}", &destination(&candidate.profile)),
        ];
        if !self.session.turns.is_empty() {
            notes.push(self.t("chat.fresh").into());
            if self.session.previous_chat.is_some() {
                notes.push(self.t("chat.replace").into());
            }
        }
        let input = self.text(cx);
        if !input.is_empty() || !self.session.attachments.is_empty() || self.skill.is_some() {
            notes.push(self.t("chat.review_draft").into());
        }
        if !self.session.attachments.is_empty() {
            let files = self
                .session
                .attachments
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>();
            notes.push(self.t("chat.files").replace("{files}", &files.join(", ")));
        }
        if let Some(skill) = &self.skill {
            notes.push(self.t("chat.skill").replace("{skill}", skill));
        }
        let mut target = candidate;
        if let ParsedInput::Command { command, .. } = parse_invocation(&input, &self.commands)
            && let Some(other) =
                self.settings.profiles.iter().find(|p| {
                    Some(&p.profile.id) == command.profile_id.as_ref() && p.profile.id != id
                })
        {
            target = other;
            notes.push(
                self.t("chat.override")
                    .replace("{command}", &command.slug)
                    .replace("{target}", &destination(&target.profile)),
            );
        }
        if target.key_state == "missing" && target.profile.auth != Auth::None {
            notes.push(self.t("chat.no_key").into());
        }
        if !target.profile.capabilities.vision
            && self.session.attachments.iter().any(|a| a.kind == "image")
        {
            notes.push(self.t("chat.needs_vision").into());
        }
        self.review_action(
            Review {
                title: "chat.change_title",
                details: notes.join("\n"),
                preview: None,
                primary: ("chat.primary", Action::Switch(id)),
                discard: None,
            },
            w,
            cx,
        )
    }

    pub(super) fn change_chat(
        &mut self,
        change: ChatChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chat_busy() {
            return;
        }
        let before = self.editor(cx);
        let had_turns = !self.session.turns.is_empty();
        if matches!(change, ChatChange::New) && self.session.active_id.is_some() {
            self.engine.assistant.stop();
        }
        let result = self
            .engine
            .assistant
            .change_chat(change.clone(), self.text(cx));
        if result.is_err() {
            self.accept_change(result, window, cx);
            return;
        }
        self.engine.audio.on_new_chat(&self.engine.host);
        self.accept_change(result, window, cx);
        let previous = self.engine.editors.borrow_mut().previous.take();
        let started = matches!(change, ChatChange::New);
        let (saved, restore, message): (_, _, String) = match change {
            ChatChange::New => (Some(before), None, self.t("chat.previous_saved").into()),
            ChatChange::Restore { keep_current } => (
                keep_current.then_some(before),
                previous,
                self.t("chat.return_done").into(),
            ),
            ChatChange::Forget => (None, Some(before), self.t("chat.forgot").into()),
            ChatChange::Switch { .. } => {
                let target = self
                    .profile()
                    .map(|p| destination(&p.profile))
                    .unwrap_or_default();
                (
                    if had_turns {
                        Some(before.clone())
                    } else {
                        previous
                    },
                    Some(before),
                    self.t("chat.changed").replace("{name}", &target),
                )
            }
        };
        self.engine.editors.borrow_mut().previous = saved;
        let skill_lost = restore.is_some_and(|editor| self.apply_editor(editor, cx));
        let mut notice: Notice = if skill_lost {
            self.t("chat.restore_skill").into()
        } else {
            message.into()
        };
        if started && self.session.previous_chat.is_some() {
            notice.action = Some(Recovery::PreviousChat);
        }
        self.notice = Some(notice);
        cx.notify();
    }

    pub(super) fn review_edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_busy() {
            return;
        }
        if self.text(cx).is_empty() && self.session.attachments.is_empty() && self.skill.is_none() {
            self.append_question(id, window, cx);
            return;
        }
        self.review_action(
            Review {
                title: "chat.add_title",
                details: self.t("chat.add_detail").into(),
                preview: None,
                primary: ("chat.append", Action::Edit(id.into())),
                discard: None,
            },
            window,
            cx,
        );
    }

    fn append_question(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(turn) = self.session.turns.iter().find(|t| t.id == id) else {
            return;
        };
        let mut text = self.text(cx);
        if !text.is_empty() {
            text.push('\n');
        }
        let start = text.len();
        text.push_str(&turn.question);
        if text.chars().count() > MAX_QUESTION {
            self.notice = Some(self.t("chat.no_room").into());
            cx.notify();
            return;
        }
        let text_only =
            !turn.attachments.is_empty() || turn.command.is_some() || turn.skill.is_some();
        let end = text.len();
        self.reading = false;
        self.set_text(text, window, cx);
        self.input
            .update(cx, |field, cx| field.set_selected_range(start..end, cx));
        self.notice = Some(
            self.t(if text_only {
                "chat.text_only"
            } else {
                "chat.draft_done"
            })
            .into(),
        );
    }

    pub(super) fn review_regeneration(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat_busy() || self.session.active_id.is_some() {
            return;
        }
        let Some(turn) = self
            .session
            .turns
            .last()
            .filter(|t| t.id == id && !t.voice_mode && t.state == "complete")
        else {
            return;
        };
        let Some(profile) = self
            .settings
            .profiles
            .iter()
            .find(|p| p.profile.id == turn.profile_id)
        else {
            self.notice = Some(self.t("error.connection_existing").into());
            cx.notify();
            return;
        };
        self.review_action(
            Review {
                title: "chat.regenerate_title",
                details: self.replay_notes(turn, &profile.profile),
                preview: None,
                primary: ("chat.regenerate", Action::Regenerate(id.into())),
                discard: None,
            },
            w,
            cx,
        )
    }

    fn replay_notes(&self, turn: &Turn, profile: &Profile) -> String {
        let mut notes = vec![
            self.t("chat.target")
                .replace("{target}", &destination(profile)),
            self.t("chat.regenerate_detail").into(),
        ];
        if !turn.attachments.is_empty() {
            notes.push(
                self.t("chat.files")
                    .replace("{files}", &turn.attachments.join(", ")),
            );
        }
        if let Some(name) = &turn.skill {
            notes.push(self.t("chat.skill").replace("{skill}", name));
        }
        if let Some(command) = &turn.command {
            notes.push(
                self.t("chat.regenerate_command")
                    .replace("{slug}", &command.slug),
            );
        }
        if let Some(service) = &turn.search_service {
            notes.push(
                self.t("chat.regenerate_search")
                    .replace("{service}", service),
            );
        }
        notes.join("\n")
    }

    pub(super) fn review_export(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        match self.engine.assistant.exchange_markdown(id) {
            Ok(text) => self.review_action(
                Review {
                    title: "chat.export",
                    details: self.t("chat.export_guide").into(),
                    preview: Some(text),
                    primary: ("chat.export_button", Action::Save(id.into())),
                    discard: None,
                },
                w,
                cx,
            ),
            Err(error) => {
                self.notice = Some(Notice::error(&error.0, self.settings.language));
                cx.notify();
            }
        }
    }

    fn save_exchange(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        let dir = dirs::document_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let prompt = cx.prompt_for_new_path(&dir, Some("Velt.md"));
        let app = self.engine.assistant.clone();
        self.pending = true;
        cx.spawn_in(w, async move |this, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(path))) => {
                    cx.background_executor()
                        .spawn(async move {
                            app.export_exchange(&id, &path)
                                .map(|_| Some("chat.exported"))
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err(velt_core::Error::message("error.local_file")),
            };
            let _ = this.update_in(cx, |this, w, cx| {
                this.pending = false;
                this.notice = match result {
                    Ok(key) => key.map(|key| this.t(key).into()),
                    Err(error) => Some(Notice::error(&error.0, this.settings.language)),
                };
                this.focus(w, cx);
                cx.notify();
            });
        })
        .detach();
    }
}
