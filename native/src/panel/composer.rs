use super::*;
use gpui_kit::component::input::Textarea;
use velt_core::{
    audio::DictationMode,
    commands::{CommandWebSearch, ContextMode, ParsedInput, parse_invocation},
    config::Auth,
};

impl Panel {
    fn bar(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let has_content = !self.session.turns.is_empty()
            || !self.session.attachments.is_empty()
            || !self.input.read(cx).value().trim().is_empty()
            || self.skill.is_some();
        let has_answer = self.session.turns.iter().any(|t| t.state == "complete");
        row()
            .h(px(48.))
            .w_full()
            .flex_shrink_0()
            .pl(px(16.))
            .pr(px(10.))
            .gap(px(2.))
            .child(
                row()
                    .gap(px(9.))
                    .flex_1()
                    .h_full()
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(
                        row()
                            .size(px(24.))
                            .rounded(px(8.))
                            .bg(p.primary)
                            .text_color(p.ink)
                            .justify_center()
                            .child(icon("terminal", 15.)),
                    )
                    .child("Velt"),
            )
            .when(
                has_answer && self.menu.is_none() && self.voice.mode != VoiceMode::Call,
                |bar| {
                    let label = self.t(if self.reading {
                        "app.return_draft"
                    } else {
                        "app.read_answer"
                    });
                    bar.child(
                        p.button("reading", label)
                            .rounded_full()
                            .h(px(30.))
                            .px(px(9.))
                            .text_size(px(12.))
                            .border_1()
                            .border_color(p.control)
                            .when(self.reading, |b| b.bg(p.selected).text_color(p.accent))
                            .child(icon("book-open", 14.))
                            .child(label)
                            .child("F6")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_reading(window, cx)),
                            ),
                    )
                },
            )
            .when(self.session.previous_chat.is_some(), |bar| {
                bar.child(
                    p.button("previous", self.t("chat.previous"))
                        .child(icon("rotate-ccw", 16.))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.review_previous(window, cx)),
                        ),
                )
            })
            .child(
                p.button("new", self.t("app.new_chat"))
                    .child(icon("plus", 16.))
                    .when(!has_content || self.busy, |b| {
                        b.opacity(0.45).cursor_default()
                    })
                    .when(has_content && !self.busy, |b| {
                        b.on_click(cx.listener(|this, _, window, cx| this.review_new(window, cx)))
                    }),
            )
            .when(
                self.engine.updates.tray_state() != velt_desktop::updater::TrayUpdateState::None,
                |bar| {
                    bar.child(
                        p.button("update", self.t("update.view"))
                            .text_color(p.accent)
                            .child(icon("download", 16.))
                            .on_click(
                                cx.listener(|this, _, w, cx| {
                                    this.settings_tab(Tab::Updates, w, cx)
                                }),
                            ),
                    )
                },
            )
            .child(self.pin(cx))
            .child(
                p.button("settings", self.t("app.settings"))
                    .child(icon("settings-2", 16.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_menu(Menu::Settings, window, cx)
                    })),
            )
            .child(
                p.button("hide", self.t("app.hide_hint"))
                    .child(icon("x", 16.))
                    .on_click(cx.listener(|this, _, w, cx| this.hide(w, cx))),
            )
    }

    fn pin(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = if self.window_control.is_some() {
            self.t(if self.settings.always_on_top {
                "app.unpin"
            } else {
                "app.pin"
            })
        } else {
            self.localized(
                "Keep open when focus changes",
                "Mantener abierto al cambiar de ventana",
            )
        };
        self.palette
            .button("pin", label)
            .when(self.settings.always_on_top, |b| {
                b.bg(self.palette.selected).text_color(self.palette.accent)
            })
            .child(icon("pin", if self.quick { 13. } else { 16. }))
            .on_click(cx.listener(|this, _, _, cx| {
                match this
                    .engine
                    .assistant
                    .config
                    .set_always_on_top(!this.settings.always_on_top)
                {
                    Ok(settings) => {
                        if let Some(window_control) = &this.window_control {
                            let _ = window_control.pin(settings.always_on_top);
                        }
                        this.settings = settings;
                    }
                    Err(e) => this.notice = Some(Notice::error(&e.0, this.settings.language)),
                }
                cx.notify();
            }))
    }

    fn offer_image(&self) -> bool {
        self.clipboard.image
            && self.session.active_id.is_none()
            && self.voice.mode != VoiceMode::Call
            && !self
                .session
                .attachments
                .iter()
                .any(|file| file.kind == "image")
    }

    fn clipboard_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let title = self.t(if self.clipboard.image {
            "app.clipboard_offer"
        } else {
            "app.paste_image"
        });
        self.palette
            .button("paste-offer", title)
            .when(self.clipboard.image, |b| {
                b.bg(self.palette.selected).text_color(self.palette.accent)
            })
            .when(!self.clipboard.image, |b| {
                b.border_1().border_color(self.palette.control)
            })
            .child(icon("clipboard-paste", 15.))
            .when(!self.quick && self.clipboard.image, |b| {
                b.px(px(8.)).h(px(28.)).child(title)
            })
            .on_click(cx.listener(|this, _, w, cx| this.attach_clipboard(true, w, cx)))
    }

    fn command_chip(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let input = self.input.read(cx).value();
        if self.quick
            || !input.starts_with('#')
            || self.session.active_id.is_some()
            || self.voice.mode == VoiceMode::Call
            || self.menu.is_some()
        {
            return None;
        }
        let ParsedInput::Command { command, .. } = parse_invocation(&input, &self.commands) else {
            return None;
        };
        let mut labels = vec![format!("#{}", command.slug)];
        if command.context_mode == ContextMode::Isolated {
            labels.push(self.t("cmd.chip_one_shot").into());
        }
        if command.web_search == CommandWebSearch::Off {
            labels.push(self.t("cmd.chip_no_search").into());
        }
        if let Some(profile) = self.settings.profiles.iter().find(|p| {
            Some(&p.profile.id) == command.profile_id.as_ref()
                && p.profile.id != self.settings.selected_profile
        }) {
            labels.push(profile.profile.name.clone());
        }
        Some(
            self.palette
                .button("clear-command", self.t("app.command_remove"))
                .bg(self.palette.selected)
                .text_color(self.palette.accent)
                .h(px(28.))
                .px(px(8.))
                .max_w_full()
                .child(icon("terminal", 14.))
                .child(div().truncate().child(labels.join(" · ")))
                .child(icon("x", 12.))
                .on_click(cx.listener(|this, _, w, cx| {
                    // Drop only the command prefix. Keep trailing whitespace in the draft.
                    let text = this.text(cx);
                    let rest = text
                        .split_once(char::is_whitespace)
                        .map_or("", |(_, arg)| arg);
                    this.set_text(rest.to_owned(), w, cx);
                })),
        )
    }

    pub(super) fn attachments(&self, cx: &mut Context<Self>) -> Div {
        self.chips(None, cx)
    }

    fn chips(&self, command: Option<Stateful<Div>>, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        row()
            .w_full()
            .flex_wrap()
            .gap(px(5.))
            .px(px(10.))
            .pt(px(9.))
            .children(command)
            .when(self.offer_image(), |v| v.child(self.clipboard_button(cx)))
            .when_some(self.skill.as_ref(), |list, skill| {
                list.child(
                    p.button("remove-skill", self.t("app.skill_remove"))
                        .text_color(p.accent)
                        .px(px(8.))
                        .h(px(28.))
                        .bg(p.selected)
                        .child(icon("book-open", 14.))
                        .child(skill.clone())
                        .child(icon("x", 12.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.skill = None;
                            this.references.clear();
                            cx.notify();
                        })),
                )
            })
            .when_some(
                self.skills
                    .iter()
                    .find(|s| Some(&s.name) == self.skill.as_ref()),
                |list, skill| {
                    list.children(skill.references.iter().enumerate().map(|(index, name)| {
                        let selected = self.references.contains(name);
                        let name = name.clone();
                        p.button(("skill-ref", index), name.clone())
                            .h(px(28.))
                            .px(px(8.))
                            .max_w(px(176.))
                            .bg(if selected { p.selected } else { p.raised })
                            .child(icon(if selected { "square-check" } else { "square" }, 13.))
                            .child(div().truncate().child(name.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if selected {
                                    this.references.retain(|v| v != &name);
                                } else {
                                    this.references.push(name.clone());
                                }
                                cx.notify();
                            }))
                    }))
                },
            )
            .children(
                self.session
                    .attachments
                    .iter()
                    .enumerate()
                    .map(|(i, file)| {
                        let id = file.id.clone();
                        let kind = if file.kind == "image" {
                            "image"
                        } else {
                            "file-text"
                        };
                        let label = self
                            .t("app.attachment_remove")
                            .replace("{name}", &file.name);
                        let text = row()
                            .gap(px(5.))
                            .child(icon(kind, 14.))
                            .child(div().max_w(px(124.)).truncate().child(file.name.clone()));
                        let chip = row()
                            .h(px(28.))
                            .rounded(px(12.))
                            .bg(p.raised)
                            .pl(px(8.))
                            .text_size(px(12.))
                            .text_color(p.muted);
                        let chip = if file.kind == "image" {
                            let file = file.clone();
                            chip.child(
                                p.button(
                                    ("preview", i),
                                    self.t("app.preview_attachment")
                                        .replace("{name}", &file.name),
                                )
                                .h(px(28.))
                                .child(text)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        if let Ok((bytes, mime)) =
                                            this.engine.assistant.attachment_image(&file.id)
                                            && let Some(format) = ImageFormat::from_mime_type(mime)
                                        {
                                            this.preview = Some((
                                                file.name.clone(),
                                                std::sync::Arc::new(Image::from_bytes(
                                                    format, bytes,
                                                )),
                                            ));
                                            this.feed_focus.focus(window, cx);
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                        } else {
                            chip.child(text)
                        };
                        chip.child(
                            p.button(("remove", i), label)
                                .min_w(px(26.))
                                .h(px(26.))
                                .child(icon("x", 12.))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.engine.assistant.remove_attachment(&id);
                                    this.refresh(window, cx);
                                    this.focus(window, cx);
                                })),
                        )
                    }),
            )
    }

    fn controls(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let active = self.session.active_id.is_some();
        let mut tools = row()
            .gap(px(4.))
            .child(
                p.button("attach", self.t("app.attach"))
                    .border_1()
                    .border_color(p.control)
                    .child(icon("paperclip", 16.))
                    .on_click(cx.listener(|this, _, w, cx| this.open_menu(Menu::Attach, w, cx))),
            )
            .when(
                self.quick && self.offer_image() || self.clipboard.unknown && !narrow && !active,
                |v| v.child(self.clipboard_button(cx)),
            )
            .child(
                p.button("skills", self.t("tab.skills"))
                    .border_1()
                    .border_color(p.control)
                    .child(icon("book-open", 16.))
                    .on_click(cx.listener(|this, _, w, cx| this.open_menu(Menu::Skills, w, cx))),
            );
        let mut actions = row()
            .gap(px(4.))
            .when(!self.quick || !stacked(&self.settings), |row| row.ml_auto());
        if let Some(profile) = self.profile() {
            let has_image = self.session.attachments.iter().any(|f| f.kind == "image");
            let input = self.input.read(cx).value();
            let blocked = input.starts_with('#')
                && matches!(
                    parse_invocation(&input, &self.commands),
                    ParsedInput::Command { command, .. } if command.web_search == CommandWebSearch::Off
                );
            let setup = !blocked && !search_available(&self.settings, has_image);
            let on = !blocked && !setup && profile.profile.tools.web_search;
            let short = self.quick || narrow;
            let title = self.t(match (setup, on, short) {
                (true, _, true) => "search.short_setup",
                (true, _, false) => "search.setup",
                (_, true, true) => "search.short_on",
                (_, false, true) => "search.short_off",
                (_, true, false) => "search.on",
                (_, false, false) => "search.off",
            });
            tools = tools.child(
                p.button("web", title)
                    .px(px(9.))
                    .gap(px(5.))
                    .when(on, |b| b.bg(p.selected).text_color(p.accent))
                    .when(!on, |b| b.border_1().border_color(p.control))
                    .child(icon("globe", 16.))
                    .when(!narrow, |b| b.child(title))
                    .when(blocked, |b| b.opacity(0.5).cursor_default())
                    .when(!blocked, |b| {
                        b.on_click(cx.listener(move |this, _, window, cx| {
                            if setup {
                                this.settings_tab(Tab::Tools, window, cx);
                            } else {
                                this.toggle_search(cx);
                            }
                        }))
                    }),
            );
            let label = format!("{} · {}", profile.profile.name, profile.profile.model);
            let missing = profile.key_state == "missing" && profile.profile.auth != Auth::None;
            actions = actions.child(
                p.button("profile", label.clone())
                    .rounded_full()
                    .px(px(8.))
                    .h(px(32.))
                    .text_size(px(12.))
                    .text_color(p.text)
                    .border_1()
                    .border_color(p.control)
                    .max_w(px(if narrow {
                        117.
                    } else if self.quick {
                        148.
                    } else {
                        200.
                    }))
                    .when(missing, |b| {
                        b.child(icon("circle-alert", 15.).text_color(p.warn))
                    })
                    .child(div().min_w_0().truncate().child(label))
                    .child(icon("chevron-down", 13.).text_color(p.muted))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_menu(Menu::Models, window, cx)),
                    ),
            );
        }
        if !active {
            actions = actions.child(self.mic_button(cx));
            if self.profile().is_some() {
                actions = actions.child(
                    p.button("phone", self.t("voice.call_start"))
                        .rounded_full()
                        .bg(p.selected)
                        .text_color(p.accent)
                        .child(icon("phone", 16.))
                        .on_click(cx.listener(|this, _, w, cx| this.start_call(w, cx))),
                );
            }
        }
        let send = self.can_send(cx);
        actions = actions.child(
            p.button("send", self.t(if active { "app.stop" } else { "app.send" }))
                .rounded_full()
                .bg(p.raised)
                .when(active, |b| {
                    b.border_1().border_color(p.control).text_color(p.text)
                })
                .when(send, |b| b.bg(p.primary).text_color(p.ink))
                .when(!send && !active, |b| b.cursor_default().tab_stop(false))
                .child(icon(
                    if active { "square" } else { "arrow-up" },
                    if active { 13. } else { 18. },
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.session.active_id.is_some() {
                        this.stop(window, cx);
                    } else if this.can_send(cx) {
                        this.request(Request::Ask, window, cx);
                    }
                })),
        );
        row()
            .gap(px(4.))
            .px(px(7.))
            .h(px(if self.quick { 48. } else { 47. }))
            .flex_shrink_0()
            .when(!self.quick || stacked(&self.settings), |r| r.w_full())
            .child(tools)
            .child(actions)
    }

    fn composer(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let command = self.command_chip(cx);
        let p = self.palette;
        let focused = self.input.focus_handle(cx).is_focused(window);
        let input = cx.weak_entity();
        let narrow = window.viewport_size().width < px(585.);
        let ready = self.session.turns.is_empty();
        let single = self.quick && !stacked(&self.settings);
        let field = Textarea::new(&self.input)
            .appearance(false)
            .bordered(false)
            .aria_label(self.t("app.question"))
            .on_paste(move |item, window, cx| {
                input
                    .update(cx, |this, cx| this.paste(item, window, cx))
                    .unwrap_or(false)
            })
            .text_size(px(self.font_size() - 15.
                + if self.quick {
                    18.
                } else if ready {
                    17.
                } else {
                    16.
                }))
            .line_height(px(25.))
            .p_0();
        column()
            .w_full()
            .flex_shrink_0()
            .bg(p.glass)
            .rounded(px(20.))
            .border_1()
            .border_color(if focused { p.primary } else { p.control })
            .shadow(vec![
                BoxShadow {
                    color: rgba(0x00000025).into(),
                    offset: point(px(0.), px(6.)),
                    blur_radius: px(18.),
                    spread_radius: px(-5.),
                    inset: false,
                },
                BoxShadow {
                    color: if focused { p.halo } else { transparent_black() },
                    offset: Point::default(),
                    blur_radius: px(0.),
                    spread_radius: px(5.),
                    inset: false,
                },
            ])
            .when(
                !self.session.attachments.is_empty()
                    || self.skill.is_some()
                    || command.is_some()
                    || (!self.quick && self.offer_image()),
                |d| d.child(self.chips(command, cx)),
            )
            .child(
                div()
                    .flex()
                    .w_full()
                    .when(single, |d| d.flex_row().items_center())
                    .when(!single, |d| d.flex_col())
                    .child(
                        div()
                            .min_w_0()
                            // Textarea adds its own 10 × 8 px inner padding.
                            .pl(px(5.))
                            .when(single, |d| d.flex_1())
                            .when(self.quick && !single, |d| d.w_full().h(px(48.)).pt(px(4.)))
                            .when(!self.quick, |d| {
                                d.w_full()
                                    .pt(px(5.))
                                    .min_h(px(if ready { 64. } else { 48. }))
                            })
                            .child(field),
                    )
                    .child(self.controls(narrow, cx)),
            )
    }

    fn footer(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let hints = if self.quick {
            vec![
                ("↵", "key.ask"),
                ("#", "key.commands"),
                ("@", "key.context"),
                ("/", "key.skills"),
                ("Esc", "key.hide"),
            ]
        } else {
            vec![("↵", "key.send"), ("⇧ ↵", "key.new_line")]
        };
        let mut keys = row()
            .gap(px(10.))
            .when(self.quick && stacked(&self.settings), |r| r.w_full())
            .when(!self.quick && self.profile().is_none(), |d| d.invisible());
        for (key, label) in hints {
            if narrow && self.quick && !matches!(key, "↵" | "Esc") {
                continue;
            }
            keys = keys.child(
                row()
                    .gap(px(4.))
                    .children(key.split(' ').map(|k| {
                        row()
                            .min_w(px(18.))
                            .h(px(18.))
                            .px(px(3.))
                            .justify_center()
                            .border_1()
                            .border_color(p.control)
                            .rounded(px(6.))
                            .font_family("Geist Mono")
                            .child(k)
                    }))
                    .child(self.t(label)),
            );
        }
        if self.quick {
            keys = keys
                .child(
                    self.pin(cx)
                        .h(px(24.))
                        .min_w(px(28.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.control),
                )
                .child(
                    p.button("expand", self.t("app.open_full_app"))
                        .h(px(24.))
                        .px(px(7.))
                        .min_w_0()
                        .border_1()
                        .border_color(p.control)
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .child(icon("maximize-2", 13.))
                        .child(self.t("app.open_full_app_short"))
                        .on_click(cx.listener(|this, _, window, cx| this.expand(window, cx))),
                );
        }
        row()
            .w_full()
            .justify_between()
            .flex_wrap()
            .gap(px(4.))
            .text_size(px(12.))
            .text_color(p.muted)
            .when(self.quick, |d| d.mt(px(7.)).px(px(4.)))
            .when(!self.quick, |d| d.mt(px(9.)).px(px(2.)))
            .child(
                row()
                    .h(px(
                        if self.quick && self.settings.fish_audio_key_state == "missing" {
                            16.
                        } else {
                            24.
                        },
                    ))
                    .gap(px(12.))
                    .child(self.t("app.temporary"))
                    .when(
                        !narrow && self.settings.fish_audio_key_state != "missing",
                        |d| {
                            d.child(
                                p.button("dictation-mode", self.t("voice.dictation_mode_switch"))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.cycle_dictation(cx)),
                                    )
                                    .gap(px(5.))
                                    .px(px(7.))
                                    .h(px(24.))
                                    .border_1()
                                    .border_color(p.control)
                                    .rounded(px(6.))
                                    .child(icon("circle-dot", 13.))
                                    .child(self.t(match self.settings.audio.dictation_mode {
                                        DictationMode::Toggle => "voice.dictation_mode_toggle",
                                        DictationMode::AutoStop => "voice.dictation_mode_auto",
                                        DictationMode::Hybrid => "voice.dictation_mode_hybrid",
                                        DictationMode::PushToTalk => "voice.dictation_mode_ptt",
                                    })),
                            )
                        },
                    ),
            )
            .child(keys)
    }

    pub(super) fn banner(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        row()
            .w_full()
            .mb(px(8.))
            .gap(px(8.))
            .pl(px(10.))
            .pr(px(3.))
            .text_size(px(13.))
            .rounded(px(10.))
            .bg(p.raised)
            .text_color(p.text)
            .child(
                div().flex_1().child(
                    self.notice
                        .as_ref()
                        .map(|n| n.text.clone())
                        .unwrap_or_default(),
                ),
            )
            .when_some(
                self.notice
                    .as_ref()
                    .and_then(|n| n.action.as_ref())
                    .filter(|_| self.menu.is_none() && self.voice.mode != VoiceMode::Call),
                |bar, action| {
                    let title = self.t(match action {
                        Recovery::Vision(_) => "app.enable_vision",
                        Recovery::Voice => "voice.settings_open",
                    });
                    bar.child(
                        p.button("notice-action", title)
                            .px(px(7.))
                            .text_color(p.accent)
                            .child(title)
                            .on_click(cx.listener(|this, _, w, cx| this.recover_notice(w, cx))),
                    )
                },
            )
            .child(
                p.button("dismiss", self.t("key.close"))
                    .child(icon("x", 14.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.notice = None;
                        cx.notify();
                    })),
            )
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let narrow = window.viewport_size().width < px(585.);
        let ready = self.session.turns.is_empty();
        let setup = self.profile().is_none();
        let mut root = column()
            .id("velt")
            .track_focus(&self.voice_focus)
            .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, w, cx| {
                this.control_changed(e.modifiers, w, cx);
            }))
            .capture_key_up(
                cx.listener(|this, e: &KeyUpEvent, w, cx| this.voice_key_up(&e.keystroke, w, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| this.release_pointer(w, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| this.release_pointer(w, cx)),
            )
            .size_full()
            .items_center()
            .overflow_hidden()
            .font_family("Geist")
            .text_size(px(self.font_size()))
            .line_height(relative(1.45))
            .bg(p.surface)
            .text_color(p.text)
            .border_1()
            .border_color(p.border)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, w, cx| {
                if this.menu != Some(Menu::Settings)
                    && this.preview.is_none()
                    && this.review.is_none()
                    && this.help.is_none()
                {
                    this.attach_paths(paths.paths().to_vec(), w, cx);
                }
            }));
        if let Some(help) = &self.help {
            return root.child(self.help_view(help, cx));
        }
        if let Some(review) = &self.review {
            return root
                .track_focus(&self.feed_focus)
                .child(self.review_view(review, cx));
        }
        if let Some((name, image)) = &self.preview {
            return root
                .track_focus(&self.feed_focus)
                .child(
                    row()
                        .h(px(48.))
                        .w_full()
                        .px(px(14.))
                        .gap(px(6.))
                        .child(div().flex_1().truncate().child(name.clone()))
                        .child(
                            p.button("close-preview", self.t("key.close"))
                                .child(icon("x", 16.))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.preview = None;
                                    this.focus(window, cx);
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    img(image.clone())
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .object_fit(ObjectFit::Contain),
                );
        }
        if self.menu == Some(Menu::Settings) {
            return root.child(self.settings_view(window, cx));
        }
        if !self.quick {
            root = root.child(self.bar(cx));
        }
        if self.voice.mode == VoiceMode::Call && self.menu.is_none() {
            return root.child(self.call_view(window, cx));
        }
        if self.menu.is_some() {
            root = root.child(self.menu_view(cx));
        } else if !ready {
            root = root.child(self.feed(cx));
            if self.session.active_id.is_some() || !self.near_end() {
                root = root.child(self.follow_control(cx));
            }
        } else if !self.quick && setup {
            root = root.child(self.setup(window.viewport_size().height < px(480.), cx));
        } else if !self.quick {
            root = root.child(
                column()
                    .w_full()
                    .max_w(px(680.))
                    .px(px(16.))
                    .h(relative(0.394))
                    .justify_end()
                    .pb(px(17.))
                    .text_size(px(25.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                    .child(self.t("app.ready_title")),
            );
        }
        if self.reading && !ready {
            return root;
        }
        let dock = column()
            .w_full()
            .flex_shrink_0()
            .when(ready && !self.quick, |d| d.max_w(px(680.)))
            .when(self.quick, |d| d.px(px(10.)).pt(px(10.)).pb(px(8.)))
            .when(!self.quick, |d| d.px(px(16.)).pb(px(10.)))
            .when(self.notice.is_some(), |d| d.child(self.banner(cx)))
            .when(self.voice.mode == VoiceMode::ReadAloud, |d| {
                d.child(self.speech_bar(cx))
            })
            .when(
                self.voice.mode == VoiceMode::Dictation || self.speech.capturing(),
                |d| d.child(self.dictation_bar(cx)),
            )
            .when(
                self.voice.mode != VoiceMode::Dictation && !self.speech.capturing(),
                |d| d.child(self.composer(window, cx)),
            )
            .when(
                ready
                    && !setup
                    && !self.quick
                    && self.menu.is_none()
                    && self.voice.mode == VoiceMode::Idle,
                |d| d.child(self.suggestions(cx)),
            )
            .when(ready && !self.quick && self.menu.is_none() && !setup, |d| {
                d.flex_grow(1.).child(div().flex_1())
            })
            .child(self.footer(narrow, cx));
        root.child(dock)
    }
}
