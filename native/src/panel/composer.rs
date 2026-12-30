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
            .h(px(44.))
            .w_full()
            .flex_shrink_0()
            .pl(px(18.))
            .pr(px(8.))
            .gap(px(2.))
            .child(
                row()
                    .gap(px(8.))
                    .flex_1()
                    .h_full()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(icon("terminal", 16.).text_color(p.accent))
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
                        p.button("reading", format!("{label} · F6"))
                            .aria_toggled(self.reading.into())
                            .when(self.reading, |b| b.bg(p.tint).text_color(p.accent))
                            .child(icon("glasses", 16.))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_reading(window, cx)),
                            ),
                    )
                },
            )
            .when(self.session.previous_chat.is_some(), |bar| {
                bar.child(
                    p.button("previous", self.t("chat.previous"))
                        .child(icon("undo-2", 16.))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.review_previous(window, cx)),
                        ),
                )
            })
            .when(has_content && !self.busy, |bar| {
                bar.child(
                    p.button("new", self.t("app.new_chat"))
                        .child(icon("square-pen", 16.))
                        .on_click(cx.listener(|this, _, window, cx| this.review_new(window, cx))),
                )
            })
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
        let pinned = self.settings.always_on_top;
        let label = self.t(if self.window_control.is_none() {
            "app.pin_wayland"
        } else if pinned {
            "app.unpin"
        } else {
            "app.pin"
        });
        self.palette
            .button("pin", label)
            .aria_toggled(pinned.into())
            .when(pinned, |b| {
                b.bg(self.palette.tint).text_color(self.palette.accent)
            })
            .child(icon("pin", 16.))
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

    /// Contextual chips above the text: an offer, an active command or a skill.
    fn chip(&self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
        self.palette
            .button(id, label)
            .h(px(26.))
            .px(px(8.))
            .max_w_full()
            .text_size(px(12.))
            .bg(self.palette.raised)
            .text_color(self.palette.text)
    }

    fn clipboard_offer(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let title = self.t("app.clipboard_offer");
        self.chip("paste-offer", title)
            .child(icon("clipboard-paste", 14.).text_color(self.palette.accent))
            .child(title)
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
            self.chip("clear-command", self.t("app.command_remove"))
                .child(icon("terminal", 14.).text_color(self.palette.accent))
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
            .gap(px(6.))
            .px(px(10.))
            .pt(px(10.))
            .children(command)
            .when(self.offer_image(), |v| v.child(self.clipboard_offer(cx)))
            .when_some(self.skill.as_ref(), |list, skill| {
                list.child(
                    self.chip("remove-skill", self.t("app.skill_remove"))
                        .child(icon("book-open", 14.).text_color(p.accent))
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
                        self.chip(("skill-ref", index), name.clone())
                            .aria_toggled(selected.into())
                            .max_w(px(176.))
                            .when(selected, |b| b.bg(p.tint).text_color(p.accent))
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
                            .h(px(26.))
                            .rounded(px(8.))
                            .bg(p.raised)
                            .pl(px(8.))
                            .text_size(px(12.))
                            .text_color(p.text);
                        let chip = if file.kind == "image" {
                            let file = file.clone();
                            chip.child(
                                p.button(
                                    ("preview", i),
                                    self.t("app.preview_attachment")
                                        .replace("{name}", &file.name),
                                )
                                .h(px(26.))
                                .text_size(px(12.))
                                .text_color(p.text)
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

    /// The model alone tells most connections apart. Add the connection's name
    /// when two of them use a model with the same short name.
    pub(super) fn model_label(&self, view: &ProfileView) -> String {
        fn short(model: &str) -> &str {
            model.rsplit('/').next().unwrap_or(model)
        }
        let profile = &view.profile;
        let name = short(&profile.model);
        if self
            .settings
            .profiles
            .iter()
            .any(|p| p.profile.id != profile.id && short(&p.profile.model) == name)
        {
            format!("{name} · {}", profile.name)
        } else {
            name.to_owned()
        }
    }

    fn search_button(
        &self,
        view: &ProfileView,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let has_image = self.session.attachments.iter().any(|f| f.kind == "image");
        let input = self.input.read(cx).value();
        let blocked = input.starts_with('#')
            && matches!(
                parse_invocation(&input, &self.commands),
                ParsedInput::Command { command, .. } if command.web_search == CommandWebSearch::Off
            );
        let setup = !blocked && !search_available(&self.settings, has_image);
        let on = !blocked && !setup && view.profile.tools.web_search;
        let title = self.t(if setup {
            "search.setup"
        } else if on {
            "search.on"
        } else {
            "search.off"
        });
        // Without a route the globe only leads to its settings. A label is
        // useful once there is a state to report.
        let state = (!setup && !narrow).then(|| {
            self.t(if on {
                "search.short_on"
            } else {
                "search.short_off"
            })
        });
        p.button("web", title)
            .aria_toggled(on.into())
            .when(on, |b| b.bg(p.tint).text_color(p.accent))
            .child(icon("globe", 16.))
            .when_some(state, |b, state| b.px(px(8.)).child(state))
            .when(blocked, |b| b.opacity(0.5).cursor_default())
            .when(!blocked, |b| {
                b.on_click(cx.listener(move |this, _, window, cx| {
                    if setup {
                        this.settings_tab(Tab::Tools, window, cx);
                    } else {
                        this.toggle_search(cx);
                    }
                }))
            })
    }

    fn controls(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let active = self.session.active_id.is_some();
        let menu = self.menu;
        let mut bar = row()
            .w_full()
            .flex_shrink_0()
            .gap(px(2.))
            .px(px(8.))
            .pb(px(8.))
            .child(
                p.button("attach", self.t("context.title"))
                    .aria_expanded(menu == Some(Menu::Attach))
                    .when(menu == Some(Menu::Attach), |b| {
                        b.bg(p.raised).text_color(p.text)
                    })
                    .child(icon("plus", 18.))
                    .on_click(cx.listener(|this, _, w, cx| this.open_menu(Menu::Attach, w, cx))),
            );
        if let Some(view) = self.profile() {
            bar = bar.child(self.search_button(view, narrow, cx));
        }
        bar = bar.child(div().flex_1().h(px(32.)).when(self.quick, |d| {
            d.on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
        }));
        if let Some(view) = self.profile() {
            let profile = &view.profile;
            let missing = view.key_state == "missing" && profile.auth != Auth::None;
            bar = bar.child(
                p.button("profile", format!("{} · {}", profile.name, profile.model))
                    .aria_expanded(menu == Some(Menu::Models))
                    .when(menu == Some(Menu::Models), |b| {
                        b.bg(p.raised).text_color(p.text)
                    })
                    .px(px(8.))
                    .gap(px(4.))
                    .flex_shrink(1.)
                    .max_w(px(if narrow { 132. } else { 236. }))
                    .when(missing, |b| {
                        b.child(icon("circle-alert", 15.).text_color(p.warn))
                    })
                    .child(div().min_w_0().truncate().child(self.model_label(view)))
                    .child(icon("chevron-down", 14.))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_menu(Menu::Models, window, cx)),
                    ),
            );
        }
        if self.quick {
            bar = bar.child(
                p.button("expand", self.t("app.open_full_app"))
                    .child(icon("maximize-2", 15.))
                    .on_click(cx.listener(|this, _, window, cx| this.expand(window, cx))),
            );
        }
        if !active {
            bar = bar.child(self.mic_button(cx));
            if self.profile().is_some() {
                bar = bar.child(
                    p.button("phone", self.t("voice.call_start"))
                        .child(icon("phone", 16.))
                        .on_click(cx.listener(|this, _, w, cx| this.start_call(w, cx))),
                );
            }
        }
        let send = self.can_send(cx);
        let label = self.t(if active { "app.stop" } else { "app.send" });
        let button = if send {
            p.filled("send", label, p.primary).px(px(0.))
        } else {
            p.button("send", label)
                .bg(p.raised)
                .when(active, |b| b.text_color(p.text))
                .when(!active, |b| b.cursor_default().tab_stop(false))
        };
        bar.child(
            button
                .ml(px(4.))
                .child(icon(
                    if active { "square" } else { "arrow-up" },
                    if active { 14. } else { 18. },
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.session.active_id.is_some() {
                        this.stop(window, cx);
                    } else if this.can_send(cx) {
                        this.request(Request::Ask, window, cx);
                    }
                })),
        )
    }

    fn composer(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let command = self.command_chip(cx);
        let p = self.palette;
        let focused = self.input.focus_handle(cx).is_focused(window);
        let input = cx.weak_entity();
        let narrow = window.viewport_size().width < px(585.);
        let ready = self.session.turns.is_empty();
        let field = Textarea::new(&self.input)
            .appearance(false)
            .bordered(false)
            .aria_label(self.t("app.question"))
            .on_paste(move |item, window, cx| {
                input
                    .update(cx, |this, cx| this.paste(item, window, cx))
                    .unwrap_or(false)
            })
            .text_size(px(self.font_size() + if self.quick { 3. } else { 0. }))
            .line_height(px(self.font_size() + 8.))
            .p_0();
        column()
            .w_full()
            .flex_shrink_0()
            // The quick entry is the window itself. Another frame inside it
            // would only repeat the same edge.
            .when(!self.quick, |d| {
                d.bg(p.layer)
                    .rounded(px(16.))
                    .border_1()
                    .border_color(if focused { p.control } else { p.border })
            })
            .when(
                !self.session.attachments.is_empty()
                    || self.skill.is_some()
                    || command.is_some()
                    || (!self.quick && self.offer_image()),
                |d| d.child(self.chips(command, cx)),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    // Textarea adds its own 10 × 8 px inner padding.
                    .px(px(6.))
                    .pt(px(if self.quick { 12. } else { 4. }))
                    .min_h(px(if self.quick {
                        62.
                    } else if ready {
                        64.
                    } else {
                        48.
                    }))
                    .child(field),
            )
            .child(self.controls(narrow, cx))
    }

    fn footer(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let active = self.session.active_id.is_some();
        let hints: &[(&str, &'static str)] = if self.menu.is_some() {
            &[
                ("↑↓", "key.move"),
                ("↵", "key.choose"),
                ("Esc", "key.close"),
            ]
        } else if narrow
            || self.profile().is_none()
            || self.voice.mode == VoiceMode::Dictation
            || self.speech.capturing()
        {
            &[]
        } else {
            &[("↵", "key.send"), ("⇧↵", "key.new_line")]
        };
        let state = if active && self.near_end() && !self.follow_paused {
            let label = self.t("chat.pause_follow");
            p.control("pause-follow", label)
                .child(label)
                .h(px(24.))
                .px(px(6.))
                .ml(px(-6.))
                .text_size(px(12.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.follow_paused = true;
                    cx.notify();
                }))
                .into_any_element()
        } else {
            self.t("app.temporary").into_any_element()
        };
        row()
            .w_full()
            .h(px(36.))
            .flex_shrink_0()
            .justify_between()
            .gap(px(12.))
            .px(px(8.))
            .text_size(px(12.))
            .text_color(p.muted)
            .child(row().gap(px(10.)).child(state).when(
                !narrow
                    && !active
                    && self.menu.is_none()
                    && self.settings.fish_audio_key_state != "missing",
                |d| {
                    let mode = self.t(match self.settings.audio.dictation_mode {
                        DictationMode::Toggle => "voice.dictation_mode_toggle",
                        DictationMode::AutoStop => "voice.dictation_mode_auto",
                        DictationMode::Hybrid => "voice.dictation_mode_hybrid",
                        DictationMode::PushToTalk => "voice.dictation_mode_ptt",
                    });
                    d.child(
                        p.button("dictation-mode", self.t("voice.dictation_mode_switch"))
                            .on_click(cx.listener(|this, _, _, cx| this.cycle_dictation(cx)))
                            .gap(px(5.))
                            .px(px(6.))
                            .h(px(24.))
                            .text_size(px(12.))
                            .child(icon("mic", 13.))
                            .child(mode),
                    )
                },
            ))
            .child(
                row()
                    .gap(px(14.))
                    .children(hints.iter().map(|(key, label)| {
                        row()
                            .gap(px(5.))
                            .child(div().text_color(p.text).child(*key))
                            .child(self.t(label))
                    })),
            )
    }

    pub(super) fn banner(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let failed = self.notice.as_ref().is_some_and(|n| n.failed);
        row()
            .w_full()
            .flex_shrink_0()
            .mb(px(8.))
            .gap(px(8.))
            .py(px(4.))
            .pl(px(12.))
            .pr(px(4.))
            .text_size(px(13.))
            .line_height(relative(1.4))
            .rounded(px(10.))
            .bg(if failed { p.well } else { p.raised })
            .text_color(p.text)
            .child(
                icon(if failed { "circle-alert" } else { "info" }, 15.).text_color(if failed {
                    p.bad
                } else {
                    p.muted
                }),
            )
            .child(
                div().flex_1().min_w_0().child(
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
                        Recovery::PreviousChat => "chat.previous",
                    });
                    bar.child(
                        p.labelled("notice-action", title)
                            .h(px(28.))
                            .text_color(p.accent)
                            .on_click(cx.listener(|this, _, w, cx| this.recover_notice(w, cx))),
                    )
                },
            )
            .child(
                p.button("dismiss", self.t("app.dismiss_error"))
                    .size(px(28.))
                    .min_w(px(28.))
                    .child(icon("x", 14.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.notice = None;
                        cx.notify();
                    })),
            )
    }

    /// Centers a dialog over the content it refers to.
    pub(super) fn dialog(&self, width: f32, content: impl IntoElement) -> Div {
        let p = self.palette;
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(20.))
            .rounded(gpui_kit::px(13.))
            .bg(p.scrim)
            .occlude()
            .child(
                p.floating()
                    .id("dialog")
                    .role(Role::Dialog)
                    .track_focus(&self.dialog_focus)
                    .w_full()
                    .max_w(px(width))
                    .max_h_full()
                    .overflow_hidden()
                    .child(content),
            )
    }

    fn preview_view(
        &self,
        name: &str,
        image: std::sync::Arc<Image>,
        cx: &mut Context<Self>,
    ) -> Div {
        column()
            .size_full()
            .child(
                row()
                    .h(px(44.))
                    .w_full()
                    .flex_shrink_0()
                    .pl(px(18.))
                    .pr(px(8.))
                    .gap(px(6.))
                    .text_size(px(13.))
                    .child(div().flex_1().truncate().child(name.to_owned()))
                    .child(
                        self.palette
                            .button("close-preview", self.t("app.close"))
                            .child(icon("x", 16.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.preview = None;
                                this.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .p(px(12.))
                    .pt_0()
                    .child(img(image).size_full().object_fit(ObjectFit::Contain)),
            )
    }

    /// Everything below the title bar while no settings, preview or call is open.
    fn workspace(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let size = window.viewport_size();
        let narrow = size.width < px(585.);
        let ready = self.session.turns.is_empty();
        let setup = self.profile().is_none();
        let start = ready && !setup && !self.quick;
        let capturing = self.voice.mode == VoiceMode::Dictation || self.speech.capturing();
        let mut view = column().w_full().flex_1().min_h_0().items_center();
        if !ready {
            // Text fades out at the edges instead of being cut by the editor.
            let fade = |angle| {
                div().absolute().left_0().right_0().bg(linear_gradient(
                    angle,
                    linear_color_stop(p.surface, 0.),
                    linear_color_stop(p.surface.opacity(0.), 1.),
                ))
            };
            view = view.child(
                column()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(self.feed(cx))
                    .child(fade(180.).top_0().h(px(14.)))
                    .child(fade(0.).bottom_0().h(px(18.))),
            );
            if self.menu.is_none() && (!self.near_end() || self.follow_paused) {
                view = view.child(self.follow_control(cx));
            }
        } else if setup && !self.quick {
            view = view.child(self.setup(size.height < px(480.), cx));
        } else if start {
            view = view.child(
                column()
                    .w_full()
                    .max_w(px(752.))
                    .flex_shrink_0()
                    .px(px(24.))
                    .pb(px(16.))
                    // A fixed offset keeps the editor in place when the list
                    // below it changes.
                    .pt(if size.height < px(430.) {
                        px(4.)
                    } else {
                        size.height * 0.11
                    })
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                    .child(self.t("app.ready_title")),
            );
        }
        if self.reading && !ready {
            return view.pb(px(12.));
        }
        let menu = self
            .menu
            .is_some()
            .then(|| self.menu_view(start, cx).into_any_element());
        let (above, below) = if start { (None, menu) } else { (menu, None) };
        view.child(
            column()
                .w_full()
                .max_w(px(752.))
                .when(!self.quick, |d| d.px(px(16.)))
                .when(start, |d| d.flex_1().min_h_0())
                .when(!start, |d| d.flex_shrink_0())
                .when(self.notice.is_some(), |d| d.child(self.banner(cx)))
                .when(self.voice.mode == VoiceMode::ReadAloud, |d| {
                    d.child(self.speech_bar(cx))
                })
                .children(above)
                .when(capturing, |d| d.child(self.dictation_bar(cx)))
                .when(!capturing, |d| d.child(self.composer(window, cx)))
                .when(start, |d| {
                    d.child(
                        column()
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .pt(px(8.))
                            .children(below)
                            .when(
                                self.menu.is_none() && self.voice.mode == VoiceMode::Idle,
                                |d| d.child(self.suggestions(size.height, cx)),
                            ),
                    )
                })
                .when(!self.quick, |d| d.child(self.footer(narrow, cx))),
        )
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        // The quick entry has room for the question only.
        if self.quick && (self.notice.is_some() || self.voice.mode != VoiceMode::Idle) {
            cx.defer_in(window, |this, w, cx| this.expand(w, cx));
        }
        let corners = gpui_kit::component::window_corner_radii(window, cx);
        // The window frame draws its hairline outside this surface.
        let inner = |radius: Pixels| (radius - gpui_kit::px(1.)).max(gpui_kit::px(0.));
        let root = column()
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
            .relative()
            .size_full()
            .items_center()
            .overflow_hidden()
            .rounded_tl(inner(corners.top_left))
            .rounded_tr(inner(corners.top_right))
            .rounded_bl(inner(corners.bottom_left))
            .rounded_br(inner(corners.bottom_right))
            .font_family("Geist")
            .text_size(px(self.font_size()))
            .line_height(relative(1.45))
            .bg(if self.quick { p.layer } else { p.surface })
            .text_color(p.text)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, w, cx| {
                if this.menu != Some(Menu::Settings)
                    && this.preview.is_none()
                    && this.review.is_none()
                    && this.help.is_none()
                {
                    this.attach_paths(paths.paths().to_vec(), w, cx);
                }
            }));
        let root = if let Some((name, image)) = &self.preview {
            root.track_focus(&self.feed_focus)
                .child(self.preview_view(name, image.clone(), cx))
        } else if self.menu == Some(Menu::Settings) {
            root.child(self.settings_view(window, cx))
        } else {
            let root = root.when(!self.quick, |r| r.child(self.bar(cx)));
            if self.voice.mode == VoiceMode::Call && self.menu.is_none() {
                root.child(self.call_view(window, cx))
            } else {
                root.child(self.workspace(window, cx))
            }
        };
        if let Some(help) = &self.help {
            root.child(self.dialog(560., self.help_view(help, cx)))
        } else if let Some(review) = &self.review {
            let width = if review.wide() { 600. } else { 440. };
            root.child(self.dialog(width, self.review_view(review, cx)))
        } else {
            root
        }
    }
}
