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

impl Panel {
    pub(super) fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notice = Some(self.t("app.copied").into());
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

    fn progress(&self, turn: &Turn, active: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let end = turn
            .steps
            .iter()
            .map(|s| s.ended_ms.unwrap_or(now))
            .max()
            .unwrap_or(now);
        let elapsed = end.saturating_sub(turn.steps[0].started_ms);
        let count = turn.steps.len();
        let summary = self
            .t(match (active, count) {
                (false, _) => "steps.worked_for",
                (true, 1) => "steps.running_one",
                (true, _) => "steps.running_many",
            })
            .replace("{count}", &count.to_string())
            .replace("{seconds}", &format!("{:.1}", elapsed as f64 / 1000.));
        let open = self.open_steps.contains(&turn.id);
        let id = turn.id.clone();
        let label = |s: &velt_core::session::Step| {
            if active && s.ended_ms.is_none() {
                match s.key.as_str() {
                    "waiting" | "retry_empty" if now.saturating_sub(s.started_ms) >= 10_000 => {
                        return self.t("turn.long_wait").into();
                    }
                    "writing" => return self.t("steps.writing").into(),
                    "waiting" => return self.t("turn.waiting").into(),
                    _ => {}
                }
            }
            s.label.render(self.settings.language)
        };
        let status = if active {
            turn.steps.last().map(label).unwrap_or_default()
        } else {
            turn.steps
                .iter()
                .filter(|s| {
                    matches!(
                        s.key.as_str(),
                        "search_web" | "search_external" | "read_sources"
                    )
                })
                .map(label)
                .collect::<Vec<_>>()
                .join(" · ")
        };
        column()
            .gap(px(4.))
            .text_color(p.muted)
            .text_size(px(13.))
            .child(
                p.button(
                    "step-summary",
                    self.t(if open { "steps.hide" } else { "steps.show" }),
                )
                .justify_start()
                .max_w_full()
                .h(px(25.))
                .px(px(4.))
                .child(summary)
                .when(!status.is_empty(), |row| {
                    row.child(div().min_w_0().truncate().child(status))
                })
                .child(icon(if open { "chevron-up" } else { "chevron-down" }, 14.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open_steps.remove(&id) {
                        this.open_steps.insert(id.clone());
                    }
                    cx.notify();
                })),
            )
            .when(open, |list| {
                list.children(turn.steps.iter().map(|s| {
                    let mut text = label(s);
                    if let Some(detail) = &s.detail {
                        text.push_str(" · ");
                        text.push_str(detail);
                    }
                    row()
                        .gap(px(7.))
                        .pl(px(8.))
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
            })
    }

    pub(super) fn follow_control(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let active = self.session.active_id.is_some();
        let pause = active && !self.follow_paused && self.near_end();
        let label = self.t(if !active {
            "app.latest"
        } else if pause {
            "chat.pause_follow"
        } else {
            "chat.follow_latest"
        });
        p.button("follow", label)
            .px(px(9.))
            .h(px(27.))
            .bg(p.raised)
            .text_size(px(12.))
            .child(icon(if pause { "pause" } else { "arrow-down" }, 14.))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.follow_paused = pause;
                if !pause {
                    this.scroll.scroll_to_bottom();
                }
                cx.notify();
            }))
    }
    pub(super) fn feed(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        column()
            .id("conversation")
            .track_focus(&self.feed_focus)
            .w_full()
            .flex_1()
            .min_h_0()
            .px(px(24.))
            .pt(px(20.))
            .pb(px(22.))
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .gap(px(24.))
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
                                        .max_w(relative(0.88))
                                        .bg(p.raised)
                                        .px(px(14.))
                                        .py(px(10.))
                                        .rounded(px(16.))
                                        .rounded_br(px(6.))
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
                                    p.button("toggle-question", label)
                                        .h(px(24.))
                                        .text_color(p.accent)
                                        .child(label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.long_questions.remove(&id) {
                                                this.long_questions.insert(id.clone());
                                            }
                                            cx.notify();
                                        })),
                                )
                            }),
                    );
                if !turn.steps.is_empty() && !failed && turn.state != "stopped" {
                    content = content.child(self.progress(turn, active, cx));
                }
                if !turn.answer.is_empty() {
                    let text = TextView::markdown("answer", answer(turn))
                        .selectable(true)
                        .style(
                            TextViewStyle::default()
                                .table_head(
                                    StyleRefinement::default()
                                        .bg(p.layer)
                                        .text_color(p.text)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .code_block(
                                    StyleRefinement::default()
                                        .bg(p.layer)
                                        .border_1()
                                        .border_color(p.control)
                                        .rounded(px(12.)),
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
                                .h(px(26.))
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
                if let Some(status) = &turn.status {
                    content = content.child(
                        div()
                            .text_size(px(13.))
                            .text_color(if failed { p.bad } else { p.muted })
                            .child(status.render(self.settings.language)),
                    );
                } else if active && turn.answer.is_empty() && turn.steps.is_empty() {
                    content = content.child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.muted)
                            .child(self.t("turn.waiting")),
                    );
                }
                if !turn.citations.is_empty() && !active {
                    content = content.child(column().gap(px(3.)).children(
                        turn.citations.iter().enumerate().map(|(index, citation)| {
                            let turn_id = turn.id.clone();
                            let source = citation.id.clone();
                            p.button(("source", index), citation.title.clone())
                                .justify_start()
                                .px(px(6.))
                                .text_color(p.accent)
                                .child(icon("external-link", 14.))
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .child(format!("{} · {}", citation.id, citation.title)),
                                )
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
                    let mut actions = row().flex_wrap().gap(px(4.));
                    if !turn.question.is_empty() {
                        let id = turn.id.clone();
                        actions = actions.child(
                            p.button("edit-question", self.t("chat.edit"))
                                .px(px(6.))
                                .h(px(28.))
                                .child(icon("pencil", 14.))
                                .child(self.t("chat.edit_short"))
                                .on_click(
                                    cx.listener(move |this, _, w, cx| this.review_edit(&id, w, cx)),
                                ),
                        );
                    }
                    if !turn.answer.is_empty() {
                        let reply = turn.answer.clone();
                        actions = actions.child(
                            p.button("copy", self.t("app.copy"))
                                .h(px(28.))
                                .px(px(6.))
                                .child(icon("copy", 14.))
                                .child(self.t("app.copy"))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.copy(reply.clone(), cx)),
                                ),
                        );
                    }
                    if turn.state == "complete"
                        && !turn.answer.trim().is_empty()
                        && self.voice.mode != VoiceMode::Call
                    {
                        let id = turn.id.clone();
                        actions =
                            actions.child(
                                p.button("speak", self.t("voice.listen"))
                                    .h(px(28.))
                                    .px(px(6.))
                                    .child(icon("volume-2", 14.))
                                    .child(self.t("voice.listen"))
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.speak(id.clone(), w, cx)
                                    })),
                            );
                    }
                    if !turn.answer.is_empty() {
                        let id = turn.id.clone();
                        actions = actions.child(
                            p.button("export-exchange", self.t("chat.export"))
                                .px(px(6.))
                                .h(px(28.))
                                .child(icon("download", 14.))
                                .child(self.t("chat.export_short"))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.review_export(&id, w, cx)
                                })),
                        );
                    }
                    if last
                        && (failed
                            || turn.state == "stopped"
                            || (turn.state == "complete" && !turn.voice_mode))
                    {
                        let complete = turn.state == "complete";
                        let label = self.t(if complete {
                            "chat.regenerate"
                        } else {
                            "app.retry"
                        });
                        actions = actions.child(
                            p.button("retry", label)
                                .px(px(6.))
                                .h(px(28.))
                                .child(icon("rotate-ccw", 14.))
                                .child(label)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if complete {
                                        this.review_regeneration(&id, window, cx);
                                    } else {
                                        this.request(Request::Retry(false), window, cx);
                                    }
                                })),
                        );
                    }
                    if last && failed {
                        let profile_id = turn.profile_id.clone();
                        if turn.search_service.is_some() {
                            actions = actions.child(
                                p.button("retry-offline", self.t("app.answer_without_search"))
                                    .px(px(6.))
                                    .h(px(28.))
                                    .child(self.t("app.answer_without_search"))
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
                            p.button("recover", self.t(label))
                                .px(px(6.))
                                .h(px(28.))
                                .child(self.t(label))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    if tab == Tab::Connections {
                                        this.recover_connection(&profile_id, w, cx);
                                    } else {
                                        this.settings_tab(tab, w, cx);
                                    }
                                })),
                        );
                    }
                    content = content.child(actions);
                    if last {
                        content = content.children(turn.follow_ups.iter().enumerate().map(
                            |(idx, prompt)| {
                                let text = prompt.clone();
                                p.button(("follow", idx), text.clone())
                                    .text_color(p.accent)
                                    .justify_start()
                                    .child(div().truncate().child(text.clone()))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.reading = false;
                                        this.set_text(text.clone(), window, cx);
                                    }))
                            },
                        ));
                    }
                }
                content
            }))
    }
}
