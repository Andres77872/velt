use super::*;
use velt_core::commands::CommandOrigin;

pub(super) struct Choice {
    key: String,
    label: String,
    detail: String,
    icon: Option<&'static str>,
}

/// The icons a command can name are limited to the ones Velt ships.
pub(super) fn glyph(command: &CommandView) -> &'static str {
    match command.icon.as_str() {
        "languages" => "languages",
        "lightbulb" => "lightbulb",
        "sparkles" => "sparkles",
        "maximize-2" => "maximize-2",
        "check" => "check",
        "minimize-2" => "minimize-2",
        "book-open" => "book-open",
        "pencil" => "pencil",
        _ => "terminal",
    }
}

pub(super) fn command_label(command: &CommandView, language: Language) -> String {
    if command.origin == CommandOrigin::Builtin && !command.modified {
        let key = match command.id.as_str() {
            "toes" => "app.action.toes",
            "toen" => "app.action.toen",
            "explain" => "app.action.explain",
            "rewrite" => "app.action.rewrite",
            "extend" => "app.action.extend",
            "fix" => "app.action.fix",
            "shorten" => "app.action.shorten",
            "define" => "app.action.define",
            _ => return command.description.clone(),
        };
        return language.text(key).into();
    }
    command.description.clone()
}

impl Panel {
    pub(super) fn open_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu == Some(menu) {
            return self.dismiss(window, cx);
        }
        if menu == Menu::Settings {
            self.settings_tab(Tab::Connections, window, cx);
            return;
        }
        self.expand(window, cx);
        self.menu = Some(menu);
        self.notice = None;
        self.reading = false;
        self.selected = 0;
        self.focus(window, cx);
        cx.notify();
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.capture = None;
        if self.form.take().is_some() {
            self.engine.audio.stop_mic_test(&self.engine.host);
            if self.voice.mode == VoiceMode::ReadAloud && self.voice.turn_id.is_none() {
                self.engine.audio.stop_speech(&self.engine.host);
            }
        }
        self.notice = None;
        self.size_call(window);
        if self.voice.mode == VoiceMode::Call {
            self.voice_focus.focus(window, cx);
        } else {
            self.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn options(&self, cx: &App) -> Vec<Choice> {
        let text = self.text(cx);
        let query = text
            .strip_prefix(['#', '/', '@'])
            .unwrap_or("")
            .to_lowercase();
        match self.menu {
            Some(Menu::Commands) => ranking::matches(&self.commands, &query)
                .into_iter()
                .map(|cmd| Choice {
                    key: cmd.slug.clone(),
                    label: format!("#{}", cmd.slug),
                    detail: command_label(cmd, self.settings.language),
                    icon: Some(glyph(cmd)),
                })
                .collect(),
            Some(Menu::Skills | Menu::Attach) => {
                let context = self.menu == Some(Menu::Attach);
                let mut choices = vec![];
                if context {
                    for (key, label, icon) in [
                        (":file", "context.file", "paperclip"),
                        (":image", "context.clipboard_image", "image"),
                        (":text", "context.clipboard_text", "clipboard-type"),
                    ] {
                        if self.t(label).to_lowercase().contains(&query) {
                            choices.push(Choice {
                                key: key.into(),
                                label: self.t(label).into(),
                                detail: String::new(),
                                icon: Some(icon),
                            });
                        }
                    }
                }
                choices.extend(
                    self.skills
                        .iter()
                        .filter(|s| {
                            s.enabled
                                && (s.name.to_lowercase().contains(&query)
                                    || s.description.to_lowercase().contains(&query))
                        })
                        .map(|s| Choice {
                            key: s.name.clone(),
                            label: if context {
                                s.name.clone()
                            } else {
                                format!("/{}", s.name)
                            },
                            detail: s.description.clone(),
                            icon: Some("book-open"),
                        }),
                );
                if context && self.t("app.manage_skills").to_lowercase().contains(&query) {
                    choices.push(Choice {
                        key: ":skills".into(),
                        label: self.t("app.manage_skills").into(),
                        detail: String::new(),
                        icon: Some("settings-2"),
                    });
                }
                if !context {
                    for (name, label, icon) in [
                        ("new", "command.new", "square-pen"),
                        ("voice", "command.voice", "phone"),
                    ] {
                        if name == "voice"
                            && (self.profile().is_none()
                                || self.settings.fish_audio_key_state == "missing"
                                || self.voice.mode != VoiceMode::Idle
                                || self.session.active_id.is_some())
                        {
                            continue;
                        }
                        if name.starts_with(&query) {
                            choices.push(Choice {
                                key: format!(":{name}"),
                                label: format!("/{name}"),
                                detail: self.t(label).into(),
                                icon: Some(icon),
                            });
                        }
                    }
                }
                choices
            }
            Some(Menu::Models) => self
                .settings
                .profiles
                .iter()
                .map(|v| Choice {
                    key: v.profile.id.clone(),
                    label: v.profile.name.clone(),
                    detail: v.profile.model.clone(),
                    icon: (v.profile.id == self.settings.selected_profile).then_some("check"),
                })
                .collect(),
            _ => vec![],
        }
    }

    pub(super) fn choose(
        &mut self,
        index: usize,
        execute: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(choice) = self.options(cx).into_iter().nth(index) else {
            return;
        };
        match self.menu {
            Some(Menu::Commands) => {
                let zero_arg = self
                    .commands
                    .iter()
                    .any(|c| c.slug == choice.key && !c.requires_input);
                self.command(&choice.key, window, cx);
                if zero_arg && execute && self.can_send(cx) {
                    self.request(Request::Ask, window, cx);
                }
            }
            Some(Menu::Skills) if !execute => {
                self.set_text(choice.label, window, cx);
                self.changed(window, cx);
            }
            Some(Menu::Attach | Menu::Skills) if choice.key.starts_with(':') => {
                if self.text(cx).starts_with(['/', '@']) {
                    self.set_text(String::new(), window, cx);
                }
                self.dismiss(window, cx);
                match choice.key.as_str() {
                    ":file" => self.pick_files(window, cx),
                    ":image" => self.attach_clipboard(true, window, cx),
                    ":text" => self.attach_clipboard(false, window, cx),
                    ":new" => self.review_new(window, cx),
                    ":voice" => self.start_call(window, cx),
                    ":skills" => self.settings_tab(Tab::Skills, window, cx),
                    _ => {}
                }
            }
            Some(Menu::Skills | Menu::Attach) => {
                self.references.clear();
                self.engine.editors.borrow_mut().recent_skill = Some(choice.key.clone());
                self.skill = Some(choice.key);
                if self.text(cx).starts_with(['/', '@']) {
                    self.set_text(String::new(), window, cx);
                }
                self.dismiss(window, cx);
            }
            Some(Menu::Models) if choice.key != self.settings.selected_profile => {
                self.review_switch(choice.key, window, cx)
            }
            _ => self.dismiss(window, cx),
        }
    }

    pub(super) fn command(&mut self, slug: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text(cx);
        let rest = if text.starts_with('#') {
            text.split_once(char::is_whitespace)
                .map_or("", |(_, arg)| arg)
        } else {
            &text
        };
        self.set_text(format!("#{slug} {rest}"), window, cx);
    }

    /// The commands used most recently, or a few common tasks on a first visit.
    /// Each row shows the text that starts it from the keyboard.
    pub(super) fn suggestions(&self, height: Pixels, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut commands = self
            .commands
            .iter()
            .filter(|c| c.enabled)
            .collect::<Vec<_>>();
        commands.sort_by_key(|c| {
            (
                std::cmp::Reverse(c.last_used_ms),
                match c.id.as_str() {
                    "toes" => 0,
                    "toen" => 1,
                    "rewrite" => 2,
                    _ => 3,
                },
            )
        });
        let count = if height < px(430.) {
            0
        } else if height < px(500.) {
            2
        } else {
            4
        };
        let item = |id: ElementId, glyph, label: String, hint: Option<String>| {
            p.control(id, label.clone())
                .w_full()
                .h(px(34.))
                .px(px(10.))
                .gap(px(10.))
                .justify_start()
                .font_weight(FontWeight::NORMAL)
                .text_size(px(14.))
                .child(icon(glyph, 15.))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .children(hint.map(|h| div().text_size(px(12.)).child(h)))
        };
        column()
            .w_full()
            .gap(px(1.))
            .children(
                commands
                    .into_iter()
                    .take(count)
                    .enumerate()
                    .map(|(i, command)| {
                        let slug = command.slug.clone();
                        item(
                            ("command", i).into(),
                            glyph(command),
                            command_label(command, self.settings.language),
                            Some(format!("#{slug}")),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| this.command(&slug, w, cx)))
                    }),
            )
            .child(
                item(
                    "more".into(),
                    "ellipsis",
                    self.t("cmd.more_actions").into(),
                    None,
                )
                .on_click(cx.listener(|this, _, w, cx| this.open_actions(w, cx))),
            )
    }

    /// Choices sit next to the editor and leave the conversation in view.
    pub(super) fn menu_view(&self, fill: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let models = self.menu == Some(Menu::Models);
        let title = self.t(if models {
            "tab.connections"
        } else if self.menu == Some(Menu::Attach) {
            "context.title"
        } else if self.menu == Some(Menu::Skills) {
            "tab.skills"
        } else {
            "tab.commands"
        });
        let options = self.options(cx);
        let empty = if self.menu == Some(Menu::Skills) && self.skills.is_empty() {
            self.localized(
                "No enabled skills. Enable one in Settings.",
                "No hay habilidades activas. Activa una en Configuración.",
            )
        } else {
            self.t("help.empty")
        };
        let list = p
            .floating()
            .w_full()
            .min_h_0()
            .max_h(px(276.))
            .p(px(5.))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(9.))
                    .pt(px(4.))
                    .pb(px(5.))
                    .text_color(p.muted)
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .child(
                column()
                    .id("options")
                    .role(Role::ListBox)
                    .aria_label(title)
                    .track_focus(&self.feed_focus)
                    .overflow_y_scroll()
                    .track_scroll(&self.menu_scroll)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when(options.is_empty(), |d| {
                        d.child(
                            div()
                                .px(px(9.))
                                .pb(px(8.))
                                .text_size(px(13.))
                                .text_color(p.muted)
                                .child(empty),
                        )
                    })
                    .children(options.into_iter().enumerate().map(|(i, choice)| {
                        let detailed = !choice.detail.is_empty();
                        p.control(("choice", i), choice.label.clone())
                            .role(Role::ListBoxOption)
                            .aria_selected(i == self.selected)
                            .w_full()
                            .px(px(9.))
                            .gap(px(10.))
                            .justify_start()
                            .font_weight(FontWeight::NORMAL)
                            .when(i == self.selected, |b| b.bg(p.raised).text_color(p.text))
                            .child(match choice.icon {
                                Some(name) => icon(name, 15.)
                                    .when(models, |i| i.text_color(p.accent))
                                    .into_any_element(),
                                None => div().size(px(15.)).flex_shrink_0().into_any_element(),
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(p.text)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    // A shared column keeps the descriptions aligned.
                                    .when(detailed, |d| d.w(relative(0.24)))
                                    .child(choice.label),
                            )
                            .when(detailed, |b| {
                                b.child(div().flex_1().min_w_0().truncate().child(choice.detail))
                            })
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.choose(i, true, w, cx)),
                            )
                    })),
            )
            .when(models, |d| {
                d.child(
                    p.control("connect", self.t("connection.new"))
                        .w_full()
                        .px(px(9.))
                        .gap(px(10.))
                        .justify_start()
                        .font_weight(FontWeight::NORMAL)
                        .child(icon("plus", 15.))
                        .child(self.t("connection.new"))
                        .on_click(cx.listener(|this, _, w, cx| this.new_connection(w, cx))),
                )
            });
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_h_0()
            .when(!fill, |d| d.flex_shrink_0().pb(px(8.)))
            .when(fill, |d| d.max_h_full())
            .child(list)
    }

    pub(super) fn toggle_search(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.session.active_id.is_some() {
            return;
        }
        if let Some(view) = self.profile() {
            let mut profile = view.profile.clone();
            profile.tools.web_search = !profile.tools.web_search;
            match self
                .engine
                .assistant
                .config
                .save_profile(profile, None, true, false)
            {
                Ok(settings) => self.settings = settings,
                Err(err) => self.notice = Some(Notice::error(&err.0, self.settings.language)),
            }
            cx.notify();
        }
    }

    pub(super) fn set_language(
        &mut self,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.engine.assistant.config.set_language(language) {
            Ok(settings) => {
                self.settings = settings;
                self.engine.refresh_tray();
                self.commands = self.engine.assistant.list_commands();
                self.placeholder(window, cx);
            }
            Err(err) => self.notice = Some(Notice::error(&err.0, self.settings.language)),
        }
        cx.notify();
    }

    pub(super) fn setup(&self, short: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let note = |glyph, text| {
            row()
                .gap(px(10.))
                .text_color(p.muted)
                .text_size(px(13.))
                .child(icon(glyph, 15.))
                .child(div().flex_1().min_w_0().child(text))
        };
        column()
            .id("setup")
            .w_full()
            .max_w(px(752.))
            .px(px(24.))
            .pb(px(12.))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(8.))
            .when(!short, |d| d.pt(px(48.)))
            .child(
                div()
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.t("app.connect")),
            )
            .child(
                div()
                    .max_w(px(460.))
                    .text_color(p.muted)
                    .child(self.t("app.connect_detail")),
            )
            .child(
                row()
                    .gap(px(8.))
                    .mt(px(8.))
                    .child(
                        p.primary("connect", self.t("connection.new"))
                            .h(px(34.))
                            .on_click(cx.listener(|this, _, w, cx| this.new_connection(w, cx))),
                    )
                    .child(
                        p.control("language", self.t("general.language"))
                            .h(px(34.))
                            .px(px(10.))
                            .child(icon("languages", 15.))
                            .child(self.localized("English", "Español"))
                            .on_click(cx.listener(|this, _, w, cx| {
                                let next = if this.settings.language == Language::Spanish {
                                    Language::English
                                } else {
                                    Language::Spanish
                                };
                                this.set_language(next, w, cx);
                            })),
                    ),
            )
            .when(!short, |d| {
                d.child(
                    column()
                        .gap(px(6.))
                        .mt(px(16.))
                        .child(note("layers", self.t("app.setup_providers_note")))
                        .child(note("key-round", self.t("app.setup_keys_note"))),
                )
            })
    }
}
