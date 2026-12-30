use super::*;
use gpui_kit::component::text::{MarkdownExtensions, TextView, TextViewStyle};
use std::sync::Arc;
use velt_core::session::Turn;

// Provider offsets count Unicode scalar values. Keep the
// source untouched for Copy, and only insert citation labels when streaming ends.
fn answer(turn: &Turn) -> String {
    let mut text = turn.answer.clone();
    if turn.state == "complete" && !turn.citations.is_empty() {
        let offsets = text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .collect::<Vec<_>>();
        let mut markers = turn
            .citations
            .iter()
            .filter_map(|c| Some((*offsets.get(c.end?)?, &c.id)))
            .collect::<Vec<_>>();
        markers.sort_by_key(|m| m.0);
        for (offset, id) in markers.into_iter().rev() {
            text.insert_str(offset, &format!(" [{id}]"));
        }
    }
    text
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Panel {
    pub(super) fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notice = Some(self.t("app.copied").into());
        cx.notify();
    }

    /// The icon confirms the copy, so the conversation keeps its position.
    fn copy_answer(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(id.to_owned());
        self.copied_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1600))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn toggle_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reading = !self.reading;
        if self.reading {
            self.feed_focus.focus(window, cx);
            self.scroll
                .scroll_to_top_of_item(self.session.turns.len().saturating_sub(1));
        } else {
            self.focus(window, cx);
        }
        cx.notify();
    }

    /// Whether the receipt says more than how long the answer took.
    fn used_tools(turn: &Turn) -> bool {
        turn.steps.iter().any(|s| {
            matches!(
                s.key.as_str(),
                "search_web" | "search_external" | "read_sources" | "retry_empty"
            )
        })
    }

    fn elapsed(&self, turn: &Turn) -> String {
        let now = now_ms();
        let end = turn
            .steps
            .iter()
            .map(|s| s.ended_ms.unwrap_or(now))
            .max()
            .unwrap_or(now);
        let start = turn.steps.first().map_or(end, |s| s.started_ms);
        let seconds = format!("{:.1}", end.saturating_sub(start) as f64 / 1000.);
        if self.settings.language == Language::Spanish {
            seconds.replace('.', ",")
        } else {
            seconds
        }
    }

    fn step_label(&self, step: &velt_core::session::Step, active: bool) -> String {
        if active && step.ended_ms.is_none() {
            match step.key.as_str() {
                "waiting" | "retry_empty" if now_ms().saturating_sub(step.started_ms) >= 10_000 => {
                    return self.t("turn.long_wait").into();
                }
                "writing" => return self.t("steps.writing").into(),
                "waiting" => return self.t("turn.waiting").into(),
                _ => {}
            }
        }
        step.label.render(self.settings.language)
    }

    fn step_toggle(&self, turn: &Turn, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.open_steps.contains(&turn.id);
        let id = turn.id.clone();
        self.palette
            .button(
                "step-summary",
                self.t(if open { "steps.hide" } else { "steps.show" }),
            )
            .aria_expanded(open)
            .h(px(28.))
            .px(px(6.))
            .gap(px(4.))
            .font_weight(FontWeight::NORMAL)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open_steps.remove(&id) {
                    this.open_steps.insert(id.clone());
                }
                cx.notify();
            }))
    }

    fn step_list(&self, turn: &Turn, active: bool) -> Div {
        let p = self.palette;
        column()
            .gap(px(4.))
            .pl(px(12.))
            .border_l_1()
            .border_color(p.border)
            .text_color(p.muted)
            .text_size(px(13.))
            .children(turn.steps.iter().map(|s| {
                let mut text = self.step_label(s, active);
                if let Some(detail) = &s.detail {
                    text.push_str(" · ");
                    text.push_str(detail);
                }
                row()
                    .gap(px(8.))
                    .child(icon(
                        if s.ended_ms.is_some() {
                            "check"
                        } else {
                            "circle-dot"
                        },
                        14.,
                    ))
                    .child(div().min_w_0().flex_1().child(text))
            }))
    }

    /// What is happening now, or what the answer drew on once it is complete.
    fn progress(&self, turn: &Turn, active: bool, cx: &mut Context<Self>) -> Div {
        let open = self.open_steps.contains(&turn.id);
        let status = if active {
            turn.steps
                .last()
                .map(|s| self.step_label(s, active))
                .unwrap_or_default()
        } else {
            turn.steps
                .iter()
                .filter(|s| {
                    matches!(
                        s.key.as_str(),
                        "search_web" | "search_external" | "read_sources" | "retry_empty"
                    )
                })
                .map(|s| self.step_label(s, active))
                .collect::<Vec<_>>()
                .join(" · ")
        };
        let time = self
            .t("steps.duration")
            .replace("{seconds}", &self.elapsed(turn));
        column()
            .gap(px(6.))
            .child(
                row().w_full().child(
                    self.step_toggle(turn, cx)
                        .ml(px(-6.))
                        .max_w_full()
                        .child(div().min_w_0().truncate().child(status))
                        .child(div().flex_shrink_0().child(format!("· {time}")))
                        .child(icon(if open { "chevron-up" } else { "chevron-down" }, 14.)),
                ),
            )
            .when(open, |list| list.child(self.step_list(turn, active)))
    }

    /// The row has its own space, so it never covers the text or its actions.
    pub(super) fn follow_control(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let active = self.session.active_id.is_some();
        let label = self.t(if active {
            "chat.follow_latest"
        } else {
            "app.latest"
        });
        row().flex_shrink_0().pb(px(8.)).child(
            p.control("follow", label)
                .h(px(28.))
                .px(px(12.))
                .rounded_full()
                .bg(p.layer)
                .border_1()
                .border_color(p.border)
                .text_color(p.text)
                .text_size(px(12.))
                .child(icon("arrow-down", 14.).text_color(p.muted))
                .child(label)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.follow_paused = false;
                    this.scroll.scroll_to_bottom();
                    cx.notify();
                })),
        )
    }

    pub(super) fn feed(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        reveal_focus(column(), &self.scroll, &self.revealed)
            .id("conversation")
            // An open list of choices takes this focus target.
            .when(self.menu.is_none(), |v| v.track_focus(&self.feed_focus))
            .w_full()
            .flex_1()
            .min_h_0()
            .px(px(24.))
            .pt(px(14.))
            .pb(px(20.))
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .gap(px(28.))
            .aria_label(self.t("app.conversation"))
            .when(self.session.context_trimmed, |v| {
                v.child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.warn)
                        .child(self.t("app.context_trimmed")),
                )
            })
            .children(self.session.turns.iter().enumerate().map(|(i, turn)| {
                let last = i + 1 == self.session.turns.len();
                let active = self.session.active_id.as_ref() == Some(&turn.id);
                let failed = turn.state == "failed";
                let id = turn.id.clone();
                let copy_code = self.t("app.copy_code");
                let long = turn.question.lines().count() > 6 || turn.question.chars().count() > 360;
                let expanded = self.long_questions.contains(&turn.id);
                let mut tags = vec![];
                if turn.alternative {
                    tags.push(self.t("chat.alternative").to_owned());
                }
                if turn.voice_mode {
                    tags.push(match turn.spoken_ms {
                        Some(ms) => self.t("voice.spoken").replace(
                            "{duration}",
                            &format!("{}:{:02}", ms / 60_000, ms / 1000 % 60),
                        ),
                        None => self.t("voice.spoken_plain").to_owned(),
                    });
                }
                if let Some(cmd) = &turn.command {
                    tags.push(format!("#{}", cmd.slug));
                    if cmd.isolated {
                        tags.push(self.t("cmd.chip_one_shot").into());
                    }
                    if let Some(name) = &cmd.profile_name {
                        tags.push(name.clone());
                    }
                }
                if let Some(skill) = &turn.skill {
                    tags.push(format!("/{skill}"));
                }
                let mut content = column()
                    .id(id.clone())
                    .w_full()
                    .max_w(px(720.))
                    .mx_auto()
                    .flex_shrink_0()
                    .gap(px(10.))
                    .line_height(relative(1.6))
                    .child(
                        column()
                            .w_full()
                            .items_end()
                            .gap(px(6.))
                            .when(!tags.is_empty(), |q| {
                                q.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.muted)
                                        .child(tags.join(" · ")),
                                )
                            })
                            .when(!turn.attachments.is_empty(), |q| {
                                q.child(
                                    row()
                                        .gap(px(6.))
                                        .text_size(px(12.))
                                        .text_color(p.muted)
                                        .child(icon("paperclip", 14.))
                                        .child(turn.attachments.join(", ")),
                                )
                            })
                            .when(!turn.question.is_empty(), |q| {
                                q.child(
                                    div()
                                        .max_w(relative(0.85))
                                        .bg(p.raised)
                                        .px(px(14.))
                                        .py(px(8.))
                                        .rounded(px(14.))
                                        .when(long && !expanded, |v| v.line_clamp(6))
                                        .child(turn.question.clone()),
                                )
                            })
                            .when(long, |q| {
                                let label = self.t(if expanded {
                                    "chat.collapse_question"
                                } else {
                                    "chat.show_question"
                                });
                                let id = turn.id.clone();
                                q.child(
                                    p.labelled("toggle-question", label)
                                        .h(px(24.))
                                        .px(px(6.))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.long_questions.remove(&id) {
                                                this.long_questions.insert(id.clone());
                                            }
                                            cx.notify();
                                        })),
                                )
                            }),
                    );
                let settled = failed || turn.state == "stopped";
                let progress = !turn.steps.is_empty() && !settled;
                if progress && (active || Self::used_tools(turn)) {
                    content = content.child(self.progress(turn, active, cx));
                }
                if !turn.answer.is_empty() {
                    let text = TextView::markdown("answer", answer(turn))
                        .selectable(true)
                        .style(
                            TextViewStyle::default()
                                .table_head(
                                    StyleRefinement::default()
                                        .bg(p.raised)
                                        .text_color(p.text)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .code_block(
                                    StyleRefinement::default()
                                        .bg(p.layer)
                                        .border_1()
                                        .border_color(p.border)
                                        .rounded(px(10.)),
                                ),
                        )
                        .stream_fade(active)
                        .markdown_extensions(MarkdownExtensions::default().raw_html(false))
                        // Never load a model-selected local file, data URL or remote image.
                        // Only source buttons below can open URLs, through velt-core.
                        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
                        .link(|_, _| None)
                        .code_block_actions(move |block, _, _| {
                            let code = block.code();
                            p.button("copy-code", copy_code)
                                .h(px(28.))
                                .min_w(px(28.))
                                .bg(p.layer)
                                .child(icon("copy", 14.))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        code.to_string(),
                                    ))
                                })
                        });
                    content = content.child(text);
                }
                // The progress line already reports a running step.
                if let Some(status) = turn.status.as_ref().filter(|_| !(active && progress)) {
                    let text = status.render(self.settings.language);
                    content = content.child(if failed {
                        row()
                            .items_start()
                            .gap(px(10.))
                            .px(px(12.))
                            .py(px(10.))
                            .rounded(px(10.))
                            .bg(p.well)
                            .text_size(px(14.))
                            .line_height(relative(1.45))
                            .child(icon("circle-alert", 16.).mt(px(2.)).text_color(p.bad))
                            .child(div().flex_1().min_w_0().child(text))
                    } else {
                        div().text_size(px(13.)).text_color(p.muted).child(text)
                    });
                } else if active && turn.answer.is_empty() && turn.steps.is_empty() {
                    content = content.child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.muted)
                            .child(self.t("turn.waiting")),
                    );
                }
                if !turn.citations.is_empty() && !active {
                    content = content.child(column().gap(px(2.)).children(
                        turn.citations.iter().enumerate().map(|(index, citation)| {
                            let turn_id = turn.id.clone();
                            let source = citation.id.clone();
                            p.button(("source", index), citation.title.clone())
                                .role(Role::Link)
                                .justify_start()
                                .h(px(28.))
                                .px(px(6.))
                                .ml(px(-6.))
                                .gap(px(8.))
                                .font_weight(FontWeight::NORMAL)
                                .child(p.key(citation.id.clone()).text_color(p.accent))
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_color(p.accent)
                                        .child(citation.title.clone()),
                                )
                                .child(icon("external-link", 14.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Ok(url) =
                                        this.engine.assistant.citation_url(&turn_id, &source)
                                    {
                                        cx.open_url(&url);
                                    }
                                }))
                        }),
                    ));
                }
                if !active {
                    let action = |id: &'static str, glyph: &'static str, label: &'static str| {
                        p.button(id, self.t(label))
                            .h(px(28.))
                            .min_w(px(28.))
                            .child(icon(glyph, 15.))
                    };
                    let mut actions = row().flex_wrap().gap(px(2.));
                    if last && settled {
                        actions = actions.child(
                            p.control("retry", self.t("app.retry"))
                                .h(px(28.))
                                .px(px(10.))
                                .mr(px(4.))
                                .bg(p.raised)
                                .text_color(p.text)
                                .child(icon("rotate-ccw", 14.))
                                .child(self.t("app.retry"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.request(Request::Retry(false), window, cx);
                                })),
                        );
                    }
                    if last && failed {
                        let profile_id = turn.profile_id.clone();
                        if turn.search_service.is_some() {
                            actions = actions.child(
                                p.labelled("retry-offline", self.t("app.answer_without_search"))
                                    .h(px(28.))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.request(Request::Retry(true), w, cx)
                                    })),
                            );
                        }
                        let recovery = turn.status.as_ref().map(|m| m.key).unwrap_or_default();
                        let (label, tab) = if recovery == "error.key_required"
                            && self
                                .settings
                                .profiles
                                .iter()
                                .any(|p| p.profile.id == profile_id && p.key_state == "missing")
                        {
                            ("app.add_key", Tab::Connections)
                        } else if recovery.contains("search") || recovery.contains("tool") {
                            ("app.open_tools", Tab::Tools)
                        } else if recovery.contains("skill") {
                            ("app.open_skills", Tab::Skills)
                        } else if recovery.contains("command") {
                            ("app.open_commands", Tab::Commands)
                        } else {
                            ("app.edit_connection", Tab::Connections)
                        };
                        actions = actions.child(
                            p.labelled("recover", self.t(label))
                                .h(px(28.))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    if tab == Tab::Connections {
                                        this.recover_connection(&profile_id, w, cx);
                                    } else {
                                        this.settings_tab(tab, w, cx);
                                    }
                                })),
                        );
                    }
                    if !turn.answer.is_empty() {
                        let reply = turn.answer.clone();
                        let id = turn.id.clone();
                        let copied = self.copied.as_ref() == Some(&turn.id);
                        actions = actions.child(
                            action("copy", if copied { "check" } else { "copy" }, "app.copy")
                                .when(copied, |b| b.text_color(p.ok))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_answer(&id, reply.clone(), cx)
                                })),
                        );
                    }
                    if turn.state == "complete"
                        && !turn.answer.trim().is_empty()
                        && self.voice.mode != VoiceMode::Call
                    {
                        let id = turn.id.clone();
                        actions =
                            actions.child(action("speak", "volume-2", "voice.listen").on_click(
                                cx.listener(move |this, _, w, cx| this.speak(id.clone(), w, cx)),
                            ));
                    }
                    if last && turn.state == "complete" && !turn.voice_mode {
                        let id = turn.id.clone();
                        actions = actions.child(
                            action("regenerate", "rotate-ccw", "chat.regenerate").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.review_regeneration(&id, window, cx)
                                }),
                            ),
                        );
                    }
                    if !turn.question.is_empty() {
                        let id = turn.id.clone();
                        actions =
                            actions.child(action("edit-question", "pencil", "chat.edit").on_click(
                                cx.listener(move |this, _, w, cx| this.review_edit(&id, w, cx)),
                            ));
                    }
                    if !turn.answer.is_empty() {
                        let id = turn.id.clone();
                        actions = actions.child(
                            action("export-exchange", "download", "chat.export").on_click(
                                cx.listener(move |this, _, w, cx| this.review_export(&id, w, cx)),
                            ),
                        );
                    }
                    let timed = progress && !Self::used_tools(turn);
                    if timed {
                        let time = self
                            .t("steps.duration")
                            .replace("{seconds}", &self.elapsed(turn));
                        actions = actions
                            .child(self.step_toggle(turn, cx).text_size(px(12.)).child(time));
                    }
                    content = content.child(actions.ml(px(if settled { 0. } else { -6. })));
                    if timed && self.open_steps.contains(&turn.id) {
                        content = content.child(self.step_list(turn, false));
                    }
                    if last && !turn.follow_ups.is_empty() {
                        content = content.child(column().gap(px(2.)).children(
                            turn.follow_ups.iter().enumerate().map(|(idx, prompt)| {
                                let text = prompt.clone();
                                p.button(("follow", idx), text.clone())
                                    .justify_start()
                                    .px(px(6.))
                                    .ml(px(-6.))
                                    .gap(px(8.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(p.text)
                                    .child(icon("corner-down-left", 14.).text_color(p.muted))
                                    .child(div().min_w_0().truncate().child(text.clone()))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.reading = false;
                                        this.set_text(text.clone(), window, cx);
                                    }))
                            }),
                        ));
                    }
                }
                content
            }))
    }
}
