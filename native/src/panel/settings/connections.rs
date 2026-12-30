use super::*;
use velt_core::config::{Auth, Dialect, Provider};
use velt_core::locale::Message;

pub(super) fn blank() -> Profile {
    serde_json::from_value(serde_json::json!({
        "name":"OpenRouter","provider":"open_router","dialect":"chat_completions","model":"",
        "tools":{"web_search":false}
    }))
    .expect("built-in OpenRouter profile")
}

impl Form {
    pub(super) fn load_profile(
        &mut self,
        profile: Profile,
        w: &mut Window,
        cx: &mut Context<Panel>,
    ) {
        for (id, value) in [
            ("name", profile.name.as_str()),
            ("model", &profile.model),
            ("model-filter", ""),
            ("base", &profile.base_url),
            ("workspace", &profile.workspace_id),
            ("header", &profile.key_header),
            ("key", ""),
        ] {
            self.set(id, value, w, cx);
        }
        self.editing = profile;
        self.clear = false;
        self.key_source = None;
        self.session_only = false;
        self.advanced = false;
        self.confirm = None;
        self.models.clear();
        self.checkpoint(cx);
        self.scroll.set_offset(Point::default());
    }

    fn draft(&self, cx: &App) -> Profile {
        let mut p = self.editing.clone();
        p.name = self.value("name", cx);
        p.model = self.value("model", cx);
        p.base_url = self.value("base", cx);
        p.workspace_id = self.value("workspace", cx);
        p.key_header = self.value("header", cx);
        p
    }
}

impl Panel {
    pub(in crate::panel) fn recover_connection(
        &mut self,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_tab(Tab::Connections, w, cx);
        if let Some(p) = self.settings.profiles.iter().find(|p| p.profile.id == id) {
            let field = if p.key_state == "missing" && p.profile.auth != Auth::None {
                "key"
            } else {
                "model"
            };
            let profile = p.profile.clone();
            if let Some(form) = self.form.as_mut() {
                form.load_profile(profile, w, cx);
                form.fields[field].update(cx, |field, cx| field.focus(w, cx));
                cx.notify();
            }
        }
    }

    fn choose_profile(&mut self, profile: Profile, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Destination::Profile(Box::new(profile)), w, cx);
    }

    fn provider(&mut self, provider: Provider, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.form().editing.provider == provider {
            return;
        }
        let mut profile = blank();
        profile.provider = provider;
        profile.name = name.into();
        profile.dialect = match provider {
            Provider::OpenAi => Dialect::Responses,
            Provider::Anthropic => Dialect::Messages,
            _ => Dialect::ChatCompletions,
        };
        self.choose_profile(profile, w, cx);
    }

    pub(super) fn save_profile(
        &mut self,
        after: Option<Destination>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending || self.session.active_id.is_some() || self.voice.mode == VoiceMode::Call {
            return;
        }
        let form = self.form();
        let mut draft = form.draft(cx);
        if let Err(err) = draft.normalize() {
            self.notice = Some(Notice::error(&err.0, self.settings.language));
            cx.notify();
            return;
        }
        let key = form.secret(cx);
        let source = form.key_source.clone();
        let (temporary, clear) = (form.session_only, form.clear);
        if let Some(old) = self
            .settings
            .profiles
            .iter()
            .find(|v| v.profile.id == draft.id)
            && old.key_state != "missing"
            && key.is_none()
            && !clear
            && (old.profile.base_url != draft.base_url
                || old.profile.auth != draft.auth
                || old.profile.workspace_id != draft.workspace_id
                || old.profile.key_header != draft.key_header)
        {
            self.notice = Some(self.t("connection.key_binding_changed").into());
            cx.notify();
            return;
        }
        let switch = self
            .profile()
            .is_none_or(|old| !old.profile.same_route(&draft));
        let app = self.engine.assistant.clone();
        let task = self.engine.runtime.spawn_blocking(move || {
            let id = draft.id.clone();
            let saved = if let Some(source) = source {
                app.config.add_model_with_session_key(draft, &source)?
            } else {
                app.config.save_profile(draft, key, temporary, clear)?
            };
            Ok(if id.is_empty() {
                saved
                    .profiles
                    .last()
                    .expect("saved profile")
                    .profile
                    .id
                    .clone()
            } else {
                id
            })
        });
        self.complete(task, w, cx, move |this, id, w, cx| {
            if switch {
                this.change_chat(
                    ChatChange::Switch {
                        profile_id: id.clone(),
                    },
                    w,
                    cx,
                );
            }
            if switch && this.settings.selected_profile != id {
                return;
            }
            this.edit().checkpoint(cx);
            this.finish_navigation(after.unwrap_or(Destination::Panel), w, cx);
            this.placeholder(w, cx);
        });
    }

    fn delete_profile(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.voice.mode == VoiceMode::Call || self.session.active_id.is_some() {
            return;
        }
        let id = self.form().editing.id.clone();
        if !self.confirm("connection.remove_title", cx) {
            return;
        }
        let app = self.engine.assistant.clone();
        let selected = id == self.settings.selected_profile;
        let task = self
            .engine
            .runtime
            .spawn_blocking(move || app.config.remove_profile(&id));
        self.complete(task, w, cx, move |this, _, w, cx| {
            if selected && !this.session.turns.is_empty() {
                this.change_chat(ChatChange::New, w, cx);
            }
            this.placeholder(w, cx);
            this.settings_tab(Tab::Connections, w, cx);
            this.notice = Some(this.t("connection.remove_done").into());
        });
    }

    fn test_profile(&mut self, models: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let f = self.form();
        let (mut profile, key, clear) = (f.draft(cx), f.secret(cx), f.clear);
        if let Some(source) = f.key_source.as_ref() {
            // The core will revalidate the destination before resolving the key.
            profile.id.clone_from(source);
        }
        let app = self.engine.assistant.clone();
        if models {
            let task = self
                .engine
                .runtime
                .spawn(async move { app.list_models(profile, key, clear).await });
            self.complete(task, w, cx, |this, list, _, cx| {
                if list.is_empty() {
                    this.notice = Some(this.t("help.empty").into());
                }
                this.edit().models = list;
                this.form().scroll.set_offset(Point::default());
                cx.notify();
            });
        } else {
            let task = self
                .engine
                .runtime
                .spawn(async move { app.test_connection_draft(profile, key, clear).await });
            self.complete(task, w, cx, |this, _, _, _| {
                this.notice = Some(this.t("connection.test_done").into())
            });
        }
    }

    pub(super) fn connections(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        let profile = &f.editing;
        let narrow = w.viewport_size().width < px(610.);
        let state = self
            .settings
            .profiles
            .iter()
            .find(|p| p.profile.id == profile.id)
            .map_or("missing", |p| p.key_state);
        let current = &self.settings.selected_profile;
        let side = column()
            .gap(px(6.))
            .flex_shrink_0()
            .when(narrow, |v| v.w_full())
            .when(!narrow, |v| v.w(px(166.)))
            .child(
                self.action(
                    "new-profile",
                    self.t("connection.new"),
                    profile.id.is_empty(),
                )
                .on_click(cx.listener(|this, _, w, cx| this.choose_profile(blank(), w, cx))),
            )
            .children(self.settings.profiles.iter().enumerate().map(|(i, item)| {
                let selected = profile.id == item.profile.id;
                let v = item.profile.clone();
                let p = self.palette;
                p.button(("connection", i), item.profile.name.clone())
                    .h_auto()
                    .justify_start()
                    .w_full()
                    .p(px(8.))
                    .border_1()
                    .border_color(if selected { p.primary } else { p.border })
                    .when(selected, |b| b.bg(p.selected))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_color(p.text)
                                    .truncate()
                                    .child(item.profile.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .w_full()
                                    .truncate()
                                    .child(item.profile.model.clone()),
                            )
                            .when(&item.profile.id == current, |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.accent)
                                        .child(self.t("connection.active_badge")),
                                )
                            }),
                    )
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.choose_profile(v.clone(), w, cx)),
                    )
            }));
        let mut body = stack()
            .min_w_0()
            .when(!narrow, |v| v.flex_1())
            .child(
                line().children(
                    [
                        (Provider::OpenRouter, "OpenRouter"),
                        (Provider::OpenAi, "OpenAI"),
                        (Provider::Anthropic, "Anthropic"),
                        (Provider::Compatible, self.t("connection.compatible")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (opt, name))| {
                        self.action(("provider", i), name, profile.provider == opt)
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.provider(opt, name, w, cx)),
                            )
                    }),
                ),
            )
            .child(self.field("name", "connection.name"))
            .child(self.field("model", "connection.model"))
            .child(
                line()
                    .child(
                        self.action("models", self.t("catalog.load"), false)
                            .on_click(cx.listener(|this, _, w, cx| this.test_profile(true, w, cx))),
                    )
                    .child(
                        self.action("test", self.t("connection.test"), false)
                            .on_click(
                                cx.listener(|this, _, w, cx| this.test_profile(false, w, cx)),
                            ),
                    ),
            );
        if !f.models.is_empty() {
            let q = f.value("model-filter", cx).to_lowercase();
            body = body
                .child(self.field("model-filter", "catalog.filter"))
                .child(
                    column()
                        .id("model-list")
                        .max_h(px(174.))
                        .overflow_y_scroll()
                        .flex_shrink_0()
                        .gap(px(3.))
                        .child(self.hint(format!(
                            "{} · {}",
                            f.models.len(),
                            self.t("connection.model")
                        )))
                        .children(
                            f.models
                                .iter()
                                .enumerate()
                                .filter(|(_, m)| {
                                    m.id.to_lowercase().contains(&q)
                                        || m.name.to_lowercase().contains(&q)
                                })
                                .take(100)
                                .map(|(i, m)| {
                                    let id = m.id.clone();
                                    let support = m.supports;
                                    self.action(("catalog", i), m.id.clone(), profile.model == m.id)
                                        .justify_start()
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            let f = this.edit();
                                            f.set("model", &id, w, cx);
                                            if let Some(value) = support.vision {
                                                f.editing.capabilities.vision = value;
                                            }
                                            if let Some(value) = support.functions {
                                                f.editing.capabilities.functions = value;
                                            }
                                            if let Some(value) = support.hosted_search {
                                                f.editing.capabilities.hosted_search = value;
                                            }
                                            f.models.clear();
                                            cx.notify();
                                        }))
                                }),
                        ),
                );
        }
        if profile.provider == Provider::Compatible {
            body = body
                .child(self.field("base", "connection.base_url"))
                .child(
                    line().children(
                        [
                            (Dialect::ChatCompletions, "Chat Completions"),
                            (Dialect::Responses, "Responses"),
                        ]
                        .map(|(d, name)| {
                            self.action(name, name, profile.dialect == d)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.edit().editing.dialect = d;
                                    cx.notify();
                                }))
                        }),
                    ),
                )
                .child(self.choices(
                    "connection.auth",
                    profile.auth,
                    &[
                        (Auth::Bearer, "connection.bearer"),
                        (Auth::Header, "connection.custom_header"),
                        (Auth::None, "connection.auth_none"),
                    ],
                    cx,
                    |this, v, _, _| this.edit().editing.auth = v,
                ))
                .when(profile.auth == Auth::Header, |v| {
                    v.child(self.field("header", "connection.header"))
                })
                .child(
                    self.check("connection.stream", profile.stream, cx, |this, _, _| {
                        this.edit().editing.stream = !this.form().editing.stream
                    }),
                );
        }
        if profile.provider == Provider::Anthropic {
            body = body.child(self.field("workspace", "connection.workspace"));
        }
        if profile.id.is_empty() && profile.provider != Provider::Compatible {
            let workspace = f.value("workspace", cx);
            let candidates: Vec<_> = self
                .settings
                .profiles
                .iter()
                .filter(|p| {
                    p.profile.provider == profile.provider
                        && p.profile.workspace_id == workspace
                        && p.key_state != "missing"
                })
                .collect();
            if !candidates.is_empty() || f.key_source.is_some() {
                body = body.child(self.heading("connection.key_source")).child(
                    line()
                        .child(
                            self.action(
                                "other-key",
                                self.t("connection.key_other"),
                                f.key_source.is_none(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit().key_source = None;
                                this.edit().models.clear();
                                cx.notify();
                            })),
                        )
                        .children(candidates.into_iter().enumerate().map(|(i, p)| {
                            let id = p.profile.id.clone();
                            self.action(
                                ("key-source", i),
                                format!("{} · {}", p.profile.name, p.profile.model),
                                f.key_source.as_ref() == Some(&id),
                            )
                            .on_click(cx.listener(
                                move |this, _, w, cx| {
                                    let f = this.edit();
                                    f.set("key", "", w, cx);
                                    f.key_source = Some(id.clone());
                                    f.models.clear();
                                    cx.notify();
                                },
                            ))
                        })),
                );
            }
        }
        if f.key_source.is_some() {
            body = body.child(self.hint(self.t("connection.key_session_copy")));
        } else if profile.auth != Auth::None {
            body = body
                .child(self.field("key", "connection.key"))
                .child(self.hint(self.status_key(state)))
                .child(self.session_option(cx))
                .when(state != "missing", |v| {
                    v.child(
                        self.check("connection.key_remove", f.clear, cx, |this, _, _| {
                            this.edit().clear = !this.form().clear
                        }),
                    )
                });
        }
        let caps = &profile.capabilities;
        body = body
            .child(
                self.check("connection.vision", caps.vision, cx, |this, _, _| {
                    this.edit().editing.capabilities.vision =
                        !this.form().editing.capabilities.vision
                }),
            )
            .child(
                self.check("connection.functions", caps.functions, cx, |this, _, _| {
                    this.edit().editing.capabilities.functions =
                        !this.form().editing.capabilities.functions
                }),
            )
            .when(profile.provider.supports_hosted_search(), |v| {
                v.child(self.check(
                    "connection.hosted_search",
                    caps.hosted_search,
                    cx,
                    |this, _, _| {
                        this.edit().editing.capabilities.hosted_search =
                            !this.form().editing.capabilities.hosted_search
                    },
                ))
            })
            .when(caps.vision && caps.functions, |v| {
                v.child(self.check(
                    "connection.vision_functions",
                    caps.vision_functions,
                    cx,
                    |this, _, _| {
                        this.edit().editing.capabilities.vision_functions =
                            !this.form().editing.capabilities.vision_functions
                    },
                ))
            })
            .when(caps.vision && caps.hosted_search, |v| {
                v.child(self.check(
                    "connection.vision_search",
                    caps.vision_search,
                    cx,
                    |this, _, _| {
                        this.edit().editing.capabilities.vision_search =
                            !this.form().editing.capabilities.vision_search
                    },
                ))
            })
            .when(!profile.id.is_empty(), |v| {
                v.child(
                    self.action("delete-profile", self.t("connection.remove"), false)
                        .text_color(self.palette.bad)
                        .on_click(cx.listener(|this, _, w, cx| this.delete_profile(w, cx))),
                )
            });
        let layout = if narrow {
            column()
        } else {
            div().flex().flex_row().items_start()
        };
        layout
            .w_full()
            .gap(px(16.))
            .flex_shrink_0()
            .child(side)
            .child(body)
    }

    pub(super) fn save_tools(
        &mut self,
        after: Option<Destination>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending {
            return;
        }
        let f = self.form();
        let key = f.secret(cx);
        let temporary = f.session_only;
        let provider = f.search;
        let app = self.engine.assistant.clone();
        let profile = f.editing.clone();
        if profile.id.is_empty() && key.is_none() {
            return;
        }
        let task = self.engine.runtime.spawn_blocking(move || {
            if let Some(secret) = key {
                app.config
                    .save_search_key(provider, Some(secret), temporary)?;
            }
            if !profile.id.is_empty() {
                app.config.save_profile(profile, None, false, false)?;
            }
            Ok(())
        });
        self.complete(task, w, cx, move |this, _, w, cx| {
            this.edit().set("key", "", w, cx);
            this.edit().checkpoint(cx);
            this.notice = Some(this.t("tools.saved").into());
            if let Some(to) = after {
                this.finish_navigation(to, w, cx);
            }
        });
    }

    fn save_search_key(&mut self, remove: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending || (remove && !self.confirm("tools.remove_key_title", cx)) {
            return;
        }
        let provider = self.form().search;
        let value = if remove { None } else { self.form().secret(cx) };
        if value.is_none() && !remove {
            self.notice = Some(
                Message::new("tools.key_needed")
                    .with("provider", provider.name())
                    .render(self.settings.language)
                    .into(),
            );
            cx.notify();
            return;
        }
        let temporary = self.form().session_only;
        let app = self.engine.assistant.clone();
        let task = self
            .engine
            .runtime
            .spawn_blocking(move || app.config.save_search_key(provider, value, temporary));
        self.complete(task, w, cx, move |this, _, w, cx| {
            this.edit().set("key", "", w, cx);
            this.notice = Some(
                Message::new(if remove {
                    "tools.remove_key_done"
                } else {
                    "tools.key_saved"
                })
                .with("provider", provider.name())
                .render(this.settings.language)
                .into(),
            );
        });
    }

    pub(super) fn tools(&self, cx: &mut Context<Self>) -> Div {
        let form = self.form();
        let p = &form.editing;
        let provider = form.search;
        let state = self
            .settings
            .search_key_states
            .get(&provider)
            .copied()
            .unwrap_or("missing");
        stack()
            .child(self.heading("tools.web_search"))
            .when(p.id.is_empty(), |v| {
                v.child(self.hint(self.t("tools.no_connection")))
            })
            .when(!p.id.is_empty(), |v| {
                v.child(self.hint(format!("{} · {}", p.name, p.model)))
                    .child(self.check(
                        "tools.allow_search",
                        p.tools.web_search,
                        cx,
                        |this, _, _| {
                            this.edit().editing.tools.web_search =
                                !this.form().editing.tools.web_search
                        },
                    ))
                    .child(
                        line()
                            .child(
                                self.action(
                                    "auto",
                                    self.t("tools.route_automatic"),
                                    p.tools.search_provider.is_none(),
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.edit().editing.tools.search_provider = None;
                                        cx.notify();
                                    },
                                )),
                            )
                            .children(SearchProvider::ALL.map(|s| {
                                self.action(
                                    ("tool", s as usize),
                                    s.name(),
                                    p.tools.search_provider == Some(s),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.edit().editing.tools.search_provider = Some(s);
                                        cx.notify();
                                    },
                                ))
                            })),
                    )
            })
            .child(self.heading("tools.search_credentials"))
            .child(line().children(SearchProvider::ALL.map(|s| {
                self.action(("search", s as usize), s.name(), s == provider)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.form().search != s {
                            this.edit().search = s;
                            this.edit().set("key", "", w, cx);
                            this.edit().confirm = None;
                            this.notice = None;
                            cx.notify();
                        }
                    }))
            })))
            .child(self.field("key", "connection.key"))
            .child(self.hint(self.status_key(state)))
            .child(self.session_option(cx))
            .child(
                line()
                    .child(
                        self.action("save-search", self.t("tools.save_key"), true)
                            .on_click(
                                cx.listener(|this, _, w, cx| this.save_search_key(false, w, cx)),
                            ),
                    )
                    .when(state != "missing", |v| {
                        v.child(
                            self.action("remove-search", self.t("tools.remove_key"), false)
                                .text_color(self.palette.bad)
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.save_search_key(true, w, cx)),
                                ),
                        )
                    }),
            )
    }
}
