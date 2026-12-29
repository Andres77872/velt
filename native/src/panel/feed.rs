use super::*;
use gpui_kit::component::text::{MarkdownExtensions, TextView, TextViewStyle};
use std::sync::Arc;
use velt_core::session::Turn;

// Provider offsets count Unicode scalar values, as in ui/lib/markdown.ts. Keep the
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
        self.notice = Some(self.t("app.copied").to_owned());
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
            .children(self.session.turns.iter().enumerate().map(|(i, turn)| {
                let last = i + 1 == self.session.turns.len();
                let active = self.session.active_id.as_ref() == Some(&turn.id);
                let failed = turn.state == "failed";
                let id = turn.id.clone();
                let copy_code = self.t("app.copy_code");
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
                                        .child(turn.question.clone()),
                                )
                            }),
                    );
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
                } else if active && turn.answer.is_empty() {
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
                    let mut actions = row().gap(px(4.));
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
                    if last && (failed || turn.state == "stopped" || turn.state == "complete") {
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
                                    let request = if complete {
                                        Request::Regenerate(id.clone())
                                    } else {
                                        Request::Retry
                                    };
                                    this.request(request, window, cx);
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
