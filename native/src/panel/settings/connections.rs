use super::*;
use velt_core::config::{Auth, Dialect, Provider};
use velt_core::locale::Message;

// Product names stay as they are in every language.
const PROVIDERS: [(Provider, &str); 4] = [
    (Provider::OpenRouter, "OpenRouter"),
    (Provider::OpenAi, "OpenAI"),
    (Provider::Anthropic, "Anthropic"),
    (Provider::Compatible, "connection.compatible"),
];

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
        self.list = false;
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

    pub(in crate::panel) fn new_connection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.settings_tab(Tab::Connections, w, cx);
        if self.form.is_some() {
            self.finish_navigation(Destination::Profile(Box::new(blank())), w, cx);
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

    pub(super) fn delete_profile(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn test_profile(&mut self, models: bool, w: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn connection_list(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let rows = self
            .settings
            .profiles
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let profile = item.profile.clone();
                let missing = item.key_state == "missing" && item.profile.auth != Auth::None;
                let active = item.profile.id == self.settings.selected_profile;
                p.control(("connection", i), item.profile.name.clone())
                    .w_full()
                    .h_auto()
                    .min_h(px(50.))
                    .px(px(10.))
                    .py(px(6.))
                    .gap(px(10.))
                    .justify_start()
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(14.))
                    .child(
                        self.caption(item.profile.name.clone(), item.profile.model.clone())
                            .overflow_hidden(),
                    )
                    .when(missing, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.warn)
                                .child(self.t("connection.key_missing_short")),
                        )
                    })
                    .when(active, |d| {
                        d.child(
                            row()
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(p.accent)
                                .child(icon("check", 13.))
                                .child(self.t("connection.active_badge")),
                        )
                    })
                    .child(icon("chevron-right", 15.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.choose_profile(profile.clone(), w, cx)
                    }))
                    .into_any_element()
            })
            .collect();
        stack().child(self.section("", rows))
    }

    fn model_field(&self, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        let view = column()
            .w_full()
            .flex_shrink_0()
            .gap(px(6.))
            .child(self.label("connection.model"))
            .child(
                row()
                    .w_full()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.input("model", "connection.model")),
                    )
                    .child(
                        self.secondary("models", self.t("catalog.load"))
                            .h(px(34.))
                            .on_click(cx.listener(|this, _, w, cx| this.test_profile(true, w, cx))),
                    ),
            );
        if f.models.is_empty() {
            return view;
        }
        let q = f.value("model-filter", cx).to_lowercase();
        let matches: Vec<_> = f
            .models
            .iter()
            .enumerate()
            .filter(|(_, m)| m.id.to_lowercase().contains(&q) || m.name.to_lowercase().contains(&q))
            .collect();
        let count = self
            .t("catalog.showing_subset")
            .replace("{shown}", &matches.len().min(100).to_string())
            .replace("{total}", &f.models.len().to_string());
        view.child(
            column()
                .w_full()
                .mt(px(4.))
                .bg(self.palette.layer)
                .border_1()
                .border_color(self.palette.border)
                .rounded(px(10.))
                .p(px(6.))
                .gap(px(4.))
                .child(self.input("model-filter", "catalog.filter"))
                .child(
                    column()
                        .id("model-list")
                        .max_h(px(174.))
                        .overflow_y_scroll()
                        .flex_shrink_0()
                        .when(matches.is_empty(), |d| {
                            d.child(self.hint(self.t("catalog.empty")).p(px(10.)))
                        })
                        .children(matches.into_iter().take(100).map(|(i, m)| {
                            let id = m.id.clone();
                            let support = m.supports;
                            self.option(
                                ("catalog", i),
                                m.id.clone(),
                                "",
                                f.editing.model == m.id,
                                cx,
                                move |this, w, cx| {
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
                                },
                            )
                        })),
                )
                .child(self.hint(count).px(px(10.)).pb(px(2.)).text_size(px(12.))),
        )
    }

    /// Reuse the key of a saved connection to the same service.
    fn key_sources(&self, cx: &mut Context<Self>) -> Option<Div> {
        let f = self.form();
        let profile = &f.editing;
        if !profile.id.is_empty() || profile.provider == Provider::Compatible {
            return None;
        }
        let workspace = f.value("workspace", cx);
        let mut rows = vec![self.option(
            "other-key",
            self.t("connection.key_other"),
            "",
            f.key_source.is_none(),
            cx,
            |this, _, _| {
                this.edit().key_source = None;
                this.edit().models.clear();
            },
        )];
        rows.extend(
            self.settings
                .profiles
                .iter()
                .filter(|p| {
                    p.profile.provider == profile.provider
                        && p.profile.workspace_id == workspace
                        && p.key_state != "missing"
                })
                .enumerate()
                .map(|(i, p)| {
                    let id = p.profile.id.clone();
                    self.option(
                        ("key-source", i),
                        p.profile.name.clone(),
                        p.profile.model.clone(),
                        f.key_source.as_ref() == Some(&id),
                        cx,
                        move |this, w, cx| {
                            let f = this.edit();
                            f.set("key", "", w, cx);
                            f.key_source = Some(id.clone());
                            f.models.clear();
                        },
                    )
                }),
        );
        (rows.len() > 1 || f.key_source.is_some())
            .then(|| self.section("connection.key_source", rows))
    }

    pub(super) fn connection_editor(&self, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        let profile = &f.editing;
        let state = self
            .settings
            .profiles
            .iter()
            .find(|p| p.profile.id == profile.id)
            .map_or("missing", |p| p.key_state);
        let compatible = profile.provider == Provider::Compatible;
        let labelled = |label, control: Div| {
            column()
                .w_full()
                .flex_shrink_0()
                .items_start()
                .gap(px(6.))
                .child(self.label(label))
                .child(control)
        };
        let mut body = stack().child(labelled(
            "connection.provider",
            self.segments(
                "provider",
                &profile.provider,
                PROVIDERS,
                cx,
                |this, value, w, cx| {
                    let name = PROVIDERS.iter().find(|(p, _)| *p == value).unwrap().1;
                    this.provider(value, this.t(name), w, cx);
                },
            ),
        ));
        if compatible {
            body = body
                .child(self.field("base", "connection.base_url"))
                .child(labelled(
                    "connection.api_format",
                    self.segments(
                        "dialect",
                        &profile.dialect,
                        [
                            (Dialect::ChatCompletions, "Chat Completions"),
                            (Dialect::Responses, "Responses"),
                        ],
                        cx,
                        |this, value, _, _| this.edit().editing.dialect = value,
                    ),
                ))
                .child(labelled(
                    "connection.auth",
                    self.segments(
                        "auth",
                        &profile.auth,
                        [
                            (Auth::Bearer, "connection.bearer"),
                            (Auth::Header, "connection.custom_header"),
                            (Auth::None, "connection.auth_none"),
                        ],
                        cx,
                        |this, value, _, _| this.edit().editing.auth = value,
                    ),
                ))
                .when(profile.auth == Auth::Header, |v| {
                    v.child(self.field("header", "connection.header"))
                });
        }
        if profile.provider == Provider::Anthropic {
            body = body.child(self.field("workspace", "connection.workspace"));
        }
        body = body.children(self.key_sources(cx));
        if f.key_source.is_some() {
            body = body.child(self.hint(self.t("connection.key_session_copy")));
        } else if profile.auth != Auth::None {
            let mut options = vec![self.session_option(cx)];
            if state != "missing" {
                options.push(self.toggle(
                    "connection.key_remove",
                    "",
                    f.clear,
                    cx,
                    |this, _, _| this.edit().clear = !this.form().clear,
                ));
            }
            body = body.child(
                column()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .child(self.field("key", "connection.key"))
                    .child(self.hint(self.status_key(state)).text_size(px(12.)))
                    .child(self.section("", options)),
            );
        }
        body = body
            .child(self.model_field(cx))
            .child(self.field("name", "connection.name"));
        let caps = &profile.capabilities;
        let mut features = vec![
            self.toggle("connection.vision", "", caps.vision, cx, |this, _, _| {
                this.edit().editing.capabilities.vision = !this.form().editing.capabilities.vision
            }),
            self.toggle(
                "connection.functions",
                "",
                caps.functions,
                cx,
                |this, _, _| {
                    this.edit().editing.capabilities.functions =
                        !this.form().editing.capabilities.functions
                },
            ),
        ];
        if profile.provider.supports_hosted_search() {
            features.push(self.toggle(
                "connection.hosted_search",
                "",
                caps.hosted_search,
                cx,
                |this, _, _| {
                    this.edit().editing.capabilities.hosted_search =
                        !this.form().editing.capabilities.hosted_search
                },
            ));
        }
        if caps.vision && caps.functions {
            features.push(self.toggle(
                "connection.vision_functions",
                "",
                caps.vision_functions,
                cx,
                |this, _, _| {
                    this.edit().editing.capabilities.vision_functions =
                        !this.form().editing.capabilities.vision_functions
                },
            ));
        }
        if caps.vision && caps.hosted_search {
            features.push(self.toggle(
                "connection.vision_search",
                "",
                caps.vision_search,
                cx,
                |this, _, _| {
                    this.edit().editing.capabilities.vision_search =
                        !this.form().editing.capabilities.vision_search
                },
            ));
        }
        if compatible {
            features.push(self.toggle(
                "connection.stream",
                "",
                profile.stream,
                cx,
                |this, _, _| this.edit().editing.stream = !this.form().editing.stream,
            ));
        }
        body.child(
            column()
                .w_full()
                .flex_shrink_0()
                .gap(px(6.))
                .child(self.section("connection.options", features))
                .child(
                    self.hint(self.t("connection.probe_note"))
                        .text_size(px(12.)),
                ),
        )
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

    fn remove_search_key(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.confirm("tools.remove_key_title", cx) {
            return;
        }
        let provider = self.form().search;
        let app = self.engine.assistant.clone();
        let task = self
            .engine
            .runtime
            .spawn_blocking(move || app.config.save_search_key(provider, None, false));
        self.complete(task, w, cx, move |this, _, w, cx| {
            this.edit().set("key", "", w, cx);
            this.notice = Some(
                Message::new("tools.remove_key_done")
                    .with("provider", provider.name())
                    .render(this.settings.language)
                    .into(),
            );
        });
    }

    fn search_key_state(&self, provider: SearchProvider) -> &'static str {
        self.settings
            .search_key_states
            .get(&provider)
            .copied()
            .unwrap_or("missing")
    }

    /// Explains what a search will do with the choices on screen.
    fn search_route(&self) -> String {
        let profile = &self.form().editing;
        let service = profile.tools.search_provider;
        let hosted =
            profile.provider.supports_hosted_search() && profile.capabilities.hosted_search;
        if !profile.tools.web_search {
            return self.t("tools.route_off").into();
        }
        if service.is_none() && hosted {
            let name = PROVIDERS
                .iter()
                .find(|(p, _)| *p == profile.provider)
                .unwrap()
                .1;
            return self.t("tools.route_hosted").replace("{provider}", name);
        }
        let service = service.unwrap_or_default();
        self.t(if self.search_key_state(service) == "missing" {
            "tools.route_missing"
        } else if !profile.capabilities.functions {
            "tools.route_require_functions"
        } else {
            "tools.route_configured"
        })
        .replace("{provider}", service.name())
    }

    fn search_key_row(&self, provider: SearchProvider, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let state = self.search_key_state(provider);
        let open = self.form().open.as_deref() == Some(provider.name());
        let status = self.t(match state {
            "session" => "connection.key_session_short",
            "saved" => "connection.key_saved",
            _ => "connection.key_missing_short",
        });
        column()
            .w_full()
            .child(
                p.control(("search", provider as usize), provider.name())
                    .aria_expanded(open)
                    .w_full()
                    .h(px(38.))
                    .px(px(10.))
                    .gap(px(10.))
                    .justify_start()
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(14.))
                    .child(self.caption(provider.name(), ""))
                    .child(div().text_size(px(12.)).child(status))
                    .child(icon(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        15.,
                    ))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let form = this.edit();
                        form.open = (!open).then(|| provider.name().into());
                        form.search = provider;
                        form.confirm = None;
                        form.set("key", "", w, cx);
                        this.notice = None;
                        if !open {
                            this.form().fields["key"].update(cx, |s, cx| s.focus(w, cx));
                        }
                        cx.notify();
                    })),
            )
            .when(open, |d| {
                d.child(
                    column()
                        .w_full()
                        .px(px(10.))
                        .pb(px(8.))
                        .gap(px(4.))
                        .child(self.input("key", "connection.key"))
                        .child(div().mx(px(-10.)).child(self.session_option(cx)))
                        .when(state != "missing", |d| {
                            d.child(
                                line().child(
                                    self.danger(
                                        "remove-search",
                                        self.t("tools.remove_key"),
                                        "tools.remove_key_title",
                                    )
                                    .ml(px(-10.))
                                    .on_click(
                                        cx.listener(|this, _, w, cx| this.remove_search_key(w, cx)),
                                    ),
                                ),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    pub(super) fn tools(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.form().editing;
        let mut view = stack();
        if p.id.is_empty() {
            view = view.child(self.hint(self.t("tools.no_connection")));
        } else {
            let services = std::iter::once((None, "tools.route_automatic"))
                .chain(SearchProvider::ALL.map(|s| (Some(s), s.name())));
            let rows = vec![
                self.toggle(
                    "tools.allow_search",
                    format!("{} · {}", p.name, p.model),
                    p.tools.web_search,
                    cx,
                    |this, _, _| {
                        this.edit().editing.tools.web_search = !this.form().editing.tools.web_search
                    },
                ),
                self.entry(
                    self.t("connection.provider"),
                    self.search_route(),
                    self.segments(
                        "tool",
                        &p.tools.search_provider,
                        services,
                        cx,
                        |this, value, _, _| this.edit().editing.tools.search_provider = value,
                    ),
                ),
            ];
            view = view.child(self.section("tools.web_search", rows));
        }
        let keys = SearchProvider::ALL
            .map(|provider| self.search_key_row(provider, cx))
            .into_iter()
            .collect();
        view.child(self.section("tools.search_credentials", keys))
    }
}
