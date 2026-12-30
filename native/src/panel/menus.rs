use super::*;
use velt_core::commands::CommandOrigin;

pub(super) struct Choice {
    key: String,
    label: String,
    detail: String,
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
                })
                .collect(),
            Some(Menu::Skills | Menu::Attach) => {
                let context = self.menu == Some(Menu::Attach);
                let mut choices = vec![];
                if context {
                    for (key, label) in [
                        (":file", "context.file"),
                        (":image", "context.clipboard_image"),
                        (":text", "context.clipboard_text"),
                    ] {
                        if self.t(label).to_lowercase().contains(&query) {
                            choices.push(Choice {
                                key: key.into(),
                                label: self.t(label).into(),
                                detail: String::new(),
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
                        }),
                );
                if !context {
                    for (name, label) in [("new", "command.new"), ("voice", "command.voice")] {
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

    pub(super) fn suggestions(&self, cx: &mut Context<Self>) -> Div {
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
        row()
            .gap(px(6.))
            .mt(px(10.))
            .flex_wrap()
            .children(
                commands
                    .into_iter()
                    .take(2)
                    .enumerate()
                    .map(|(i, command)| {
                        let label = command_label(command, self.settings.language);
                        let slug = command.slug.clone();
                        let glyph = match command.icon.as_str() {
                            "languages" => "languages",
                            "book-open" => "book-open",
                            "check" => "check",
                            "pencil" => "pencil",
                            "minimize-2" => "minimize-2",
                            _ => "terminal",
                        };
                        p.button(("command", i), label.clone())
                            .rounded_full()
                            .bg(p.layer)
                            .border_1()
                            .border_color(p.control)
                            .px(px(10.))
                            .h(px(32.))
                            .max_w_full()
                            .child(icon(glyph, 14.).text_color(p.accent))
                            .child(div().truncate().child(label))
                            .on_click(cx.listener(move |this, _, w, cx| this.command(&slug, w, cx)))
                    }),
            )
            .child(
                p.button("more", self.t("cmd.more_actions"))
                    .rounded_full()
                    .bg(p.layer)
                    .border_1()
                    .border_color(p.control)
                    .px(px(10.))
                    .h(px(32.))
                    .child(icon("plus", 14.).text_color(p.accent))
                    .child(self.t("cmd.more_actions"))
                    .on_click(cx.listener(|this, _, w, cx| this.open_actions(w, cx))),
            )
    }

    pub(super) fn menu_view(&self, cx: &mut Context<Self>) -> Div {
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
        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(24.))
            .pb(px(12.))
            .gap(px(6.))
            .child(
                row()
                    .justify_between()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title)
                    .child(
                        p.button("close", self.t("key.close"))
                            .child(icon("x", 14.))
                            .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                    ),
            )
            .child(
                column()
                    .id("options")
                    .track_focus(&self.feed_focus)
                    .overflow_y_scroll()
                    .track_scroll(&self.menu_scroll)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(px(3.))
                    .when(options.is_empty(), |d| {
                        d.child(div().text_color(p.muted).child(empty))
                    })
                    .children(options.into_iter().enumerate().map(|(i, choice)| {
                        p.button(("choice", i), choice.label.clone())
                            .justify_start()
                            .px(px(10.))
                            .gap(px(12.))
                            .when(i == self.selected, |b| {
                                b.bg(p.selected).text_color(p.accent)
                            })
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .max_w(relative(0.5))
                                    .truncate()
                                    .child(choice.label),
                            )
                            .child(div().flex_1().truncate().child(choice.detail))
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.choose(i, true, w, cx)),
                            )
                    })),
            )
            .when(models, |d| {
                d.child(
                    p.button("connect", self.t("connection.new"))
                        .justify_start()
                        .text_color(p.accent)
                        .child(icon("plus", 15.))
                        .child(self.t("connection.new"))
                        .on_click(
                            cx.listener(|this, _, w, cx| this.open_menu(Menu::Settings, w, cx)),
                        ),
                )
            })
            .child(
                div()
                    .text_color(p.muted)
                    .text_size(px(12.))
                    .child(self.t("app.cmd_help")),
            )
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

    fn change_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let language = if self.settings.language == Language::Spanish {
            Language::English
        } else {
            Language::Spanish
        };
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

    pub(super) fn language(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.palette
            .button("language", self.t("general.language"))
            .px(px(10.))
            .border_1()
            .border_color(self.palette.control)
            .child(icon("languages", 15.))
            .child(self.localized("English", "Español"))
            .on_click(cx.listener(|this, _, w, cx| this.change_language(w, cx)))
    }

    pub(super) fn setup(&self, short: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        column()
            .id("setup")
            .w_full()
            .max_w(px(680.))
            .px(px(16.))
            .py(px(if short { 2. } else { 10. }))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(if short { 6. } else { 9. }))
            .when(!short, |d| {
                d.justify_center().child(
                    row()
                        .size(px(40.))
                        .justify_center()
                        .rounded(px(12.))
                        .bg(p.selected)
                        .text_color(p.accent)
                        .child(icon("plug", 20.)),
                )
            })
            .child(
                div()
                    .text_size(px(if short { 21. } else { 26. }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.t("app.connect")),
            )
            .child(
                div()
                    .max_w(px(440.))
                    .text_color(p.muted)
                    .child(self.t("app.connect_detail")),
            )
            .child(
                row()
                    .gap(px(8.))
                    .my(px(6.))
                    .child(
                        p.button("connect", self.t("connection.new"))
                            .bg(p.primary)
                            .text_color(p.ink)
                            .px(px(12.))
                            .child(icon("plus", 16.))
                            .child(self.t("connection.new"))
                            .on_click(
                                cx.listener(|this, _, w, cx| this.open_menu(Menu::Settings, w, cx)),
                            ),
                    )
                    .child(self.language(cx)),
            )
            .when(!short, |d| {
                d.child(
                    row()
                        .gap(px(8.))
                        .text_color(p.muted)
                        .text_size(px(12.))
                        .child(icon("key-round", 14.).text_color(p.ok))
                        .child(self.localized(
                            "Keyring or session only",
                            "Llavero del sistema o solo esta sesión",
                        )),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .text_color(p.muted)
                        .text_size(px(12.))
                        .child(icon("globe", 14.).text_color(p.ok))
                        .child(self.localized(
                            "OpenRouter, OpenAI, Anthropic and compatible providers",
                            "OpenRouter, OpenAI, Anthropic y proveedores compatibles",
                        )),
                )
            })
    }
}
