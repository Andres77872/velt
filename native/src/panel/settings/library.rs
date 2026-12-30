use super::*;
use gpui_kit::component::input::Textarea;
use velt_core::commands::{CommandOrigin, CommandWebSearch, ContextMode};
use velt_core::skills::load_import;

enum Files {
    ImportCommands,
    ExportCommands,
    ImportSkill,
    ExportSkill(String),
    Reference(String),
}

impl Panel {
    fn library_files(&mut self, operation: Files, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let directory = matches!(operation, Files::ExportCommands | Files::ExportSkill(_));
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: false,
            prompt: None,
        });
        let app = self.engine.assistant.clone();
        let lang = self.settings.language;
        let task = self.engine.runtime.spawn(async move {
            let files = prompt
                .await
                .ok()
                .and_then(|f| f.ok())
                .ok_or_else(|| velt_core::Error::message("error.local_file"))?;
            let Some(path) = files.and_then(|v| v.into_iter().next()) else {
                return Ok(None);
            };
            tokio::task::spawn_blocking(move || {
                let result = match operation {
                    Files::ImportCommands => {
                        let changes = app.commands.import_from(&path)?;
                        lang.text("cmd.imported")
                            .replace("{added}", &changes.added.to_string())
                            .replace("{overrides}", &changes.updated_overrides.to_string())
                            .replace("{skipped}", &changes.skipped.to_string())
                    }
                    Files::ExportCommands => {
                        let dest = path.join("velt-commands.json");
                        if dest.try_exists().unwrap_or(true) {
                            return Err(velt_core::Error::message("error.export_exists"));
                        }
                        app.commands.export_to(&dest)?;
                        lang.text("cmd.exported").into()
                    }
                    Files::ImportSkill => {
                        app.skills.save(&load_import(&path)?, None, true)?;
                        lang.text("skill.saved").into()
                    }
                    Files::ExportSkill(name) => {
                        app.skills.export(&name, &path)?;
                        lang.text("skill.export").into()
                    }
                    Files::Reference(name) => {
                        app.skills.add_reference(&name, &path)?;
                        lang.text("skill.saved").into()
                    }
                };
                Ok(Some(result))
            })
            .await
            .map_err(|_| velt_core::Error::message("error.worker"))?
        });
        self.complete(task, w, cx, |this, notice, _, cx| {
            this.notice = notice.map(Notice::from);
            this.reload_library(cx);
        });
    }

    fn reload_library(&mut self, cx: &mut Context<Self>) {
        let app = &self.engine.assistant;
        self.settings = app.config.view();
        self.commands = app.list_commands();
        self.skills = app.skills.list(&self.settings.disabled_skills);
        if self
            .skill
            .as_ref()
            .is_some_and(|id| !self.skills.iter().any(|s| &s.name == id && s.enabled))
        {
            self.skill = None;
            self.references.clear();
        }
        cx.notify();
    }

    fn edit_command(
        &mut self,
        command: Option<CommandView>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = if let Some(c) = command {
            SaveCommandInput {
                id: Some(c.id),
                slug: c.slug,
                description: c.description,
                argument_hint: c.argument_hint,
                icon: Some(c.icon),
                aliases: c.aliases,
                prompt: c.prompt,
                requires_input: c.requires_input,
                web_search: c.web_search,
                context_mode: c.context_mode,
                profile_id: c.profile_id,
                enabled: c.enabled,
            }
        } else {
            SaveCommandInput {
                id: None,
                slug: String::new(),
                description: String::new(),
                argument_hint: String::new(),
                icon: None,
                aliases: vec![],
                prompt: String::new(),
                requires_input: true,
                web_search: CommandWebSearch::Off,
                context_mode: ContextMode::Isolated,
                profile_id: None,
                enabled: true,
            }
        };
        let f = self.edit();
        f.set("slug", &input.slug, w, cx);
        f.set("description", &input.description, w, cx);
        f.set("aliases", &input.aliases.join(", "), w, cx);
        f.set("hint", &input.argument_hint, w, cx);
        f.body = Some(cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(3, 12)
                .default_value(input.prompt.clone())
        }));
        f.command = Some(input);
        f.checkpoint(cx);
        f.scroll.set_offset(Point::default());
        f.fields["slug"].update(cx, |s, cx| s.focus(w, cx));
        self.notice = None;
        cx.notify();
    }

    fn edit_skill(
        &mut self,
        name: Option<&str>,
        duplicate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (source, body) = if let Some(name) = name {
            match self.engine.assistant.skills.read(name, true) {
                Ok(file) => {
                    let original = if duplicate {
                        (String::new(), None)
                    } else {
                        (name.into(), Some(file.summary.revision))
                    };
                    (original, file.markdown)
                }
                Err(e) => {
                    self.notice = Some(Notice::error(&e.0, self.settings.language));
                    cx.notify();
                    return;
                }
            }
        } else {
            (
                (String::new(), None),
                "---\nname: \ndescription: \n---\n\n".into(),
            )
        };
        let f = self.edit();
        f.skill = Some(source);
        f.skill_input(body, true, w, cx);
        if duplicate && f.skill_extra.is_some() {
            f.set("skill-name", "", w, cx);
        }
        f.checkpoint(cx);
        self.notice = f
            .skill_extra
            .is_none()
            .then(|| self.t("skill.raw_fallback").into());
        cx.notify();
    }

    pub(super) fn save_entry(
        &mut self,
        after: Option<Destination>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let f = self.form();
        let app = &self.engine.assistant;
        let Some(body) = &f.body else { return };
        let text = body.read(cx).value().to_string();
        let result = if let Some(mut command) = f.command.clone() {
            command.slug = f.value("slug", cx);
            command.description = f.value("description", cx);
            command.argument_hint = f.value("hint", cx);
            command.aliases = f
                .value("aliases", cx)
                .split(',')
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .map(str::to_owned)
                .collect();
            command.prompt = text;
            app.commands.save(command).map(|_| "cmd.saved")
        } else if let Some((name, rev)) = &f.skill {
            app.skills
                .save(
                    &f.skill_markdown(cx),
                    rev.as_deref(),
                    app.config.skill_enabled(name),
                )
                .map(|_| "skill.saved")
        } else {
            return;
        };
        match result {
            Ok(key) => {
                self.reload_library(cx);
                self.finish_navigation(after.unwrap_or(Destination::Tab(self.form().tab)), w, cx);
                self.notice = Some(self.t(key).into());
            }
            Err(err) => self.notice = Some(Notice::error(&err.0, self.settings.language)),
        }
        cx.notify();
    }

    fn library_action(&mut self, res: velt_core::Result<()>, cx: &mut Context<Self>) {
        self.notice = res
            .err()
            .map(|e| Notice::error(&e.0, self.settings.language));
        self.reload_library(cx);
    }

    /// Buttons for the whole section, beside its title.
    pub(super) fn library_actions(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let bar = row().flex_shrink_0().gap(px(4.));
        match self.form().tab {
            Tab::Connections => bar.child(
                self.secondary("new-profile", self.t("connection.new"))
                    .on_click(cx.listener(|this, _, w, cx| this.new_connection(w, cx))),
            ),
            Tab::Commands => bar
                .child(
                    p.button("import", self.t("cmd.import"))
                        .child(icon("download", 16.))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.library_files(Files::ImportCommands, w, cx)
                        })),
                )
                .child(
                    p.button("export", self.t("cmd.export"))
                        .child(icon("upload", 16.))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.library_files(Files::ExportCommands, w, cx)
                        })),
                )
                .child(
                    self.secondary("new-command", self.t("cmd.new"))
                        .on_click(cx.listener(|this, _, w, cx| this.edit_command(None, w, cx))),
                ),
            Tab::Skills => bar
                .child(
                    p.button("import", self.t("skill.import"))
                        .child(icon("download", 16.))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.library_files(Files::ImportSkill, w, cx)
                        })),
                )
                .child(
                    self.secondary("new-skill", self.t("skill.new")).on_click(
                        cx.listener(|this, _, w, cx| this.edit_skill(None, false, w, cx)),
                    ),
                ),
            _ => bar,
        }
    }

    /// The row opens the editor. The menu and the switch are separate targets.
    #[allow(clippy::too_many_arguments)]
    fn library_row(
        &self,
        index: usize,
        key: String,
        content: Div,
        name: &str,
        enabled: bool,
        more: Vec<Stateful<Div>>,
        edit: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        toggle: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let open = self.form().open.as_ref() == Some(&key);
        let switch = self.t(if enabled {
            "cmd.enabled"
        } else {
            "cmd.disabled"
        });
        column()
            .w_full()
            .child(
                row()
                    .w_full()
                    .gap(px(2.))
                    .child(
                        p.control(("edit", index), format!("{} {name}", self.t("cmd.edit")))
                            .flex_1()
                            .min_w_0()
                            .h_auto()
                            .min_h(px(38.))
                            .px(px(10.))
                            .py(px(5.))
                            .justify_start()
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(14.))
                            .child(content.flex_1().min_w_0())
                            .on_click(cx.listener(move |this, _, w, cx| edit(this, w, cx))),
                    )
                    .child(
                        p.button(("more", index), self.t("app.more_options"))
                            .aria_expanded(open)
                            .when(open, |b| b.bg(p.raised).text_color(p.text))
                            .child(icon("ellipsis", 16.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let form = this.edit();
                                form.open = (!open).then(|| key.clone());
                                form.confirm = None;
                                this.notice = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        p.button(("enable", index), format!("{name} · {switch}"))
                            .role(Role::Switch)
                            .aria_toggled(enabled.into())
                            .px(px(8.))
                            .child(p.switch(enabled))
                            .on_click(cx.listener(move |this, _, w, cx| toggle(this, w, cx))),
                    ),
            )
            .when(open, |d| d.child(line().gap(px(2.)).children(more)))
            .into_any_element()
    }

    pub(super) fn commands_screen(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let f = self.form();
        if let Some(command) = &f.command {
            return self.command_editor(command, cx);
        }
        let q = f.value("filter", cx).to_lowercase();
        let row_for = |i: usize, c: &CommandView, cx: &mut Context<Self>| {
            let builtin = c.origin == CommandOrigin::Builtin;
            let (editing, copy) = (c.clone(), c.clone());
            let (slug, id, other) = (c.slug.clone(), c.id.clone(), c.id.clone());
            let enable = !c.enabled;
            let confirmation = format!("cmd-{other}");
            let mut more = vec![];
            if c.enabled {
                more.push(
                    p.labelled(("use-cmd", i), self.t("cmd.use"))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.dismiss(w, cx);
                            this.command(&slug, w, cx);
                        })),
                );
            }
            more.push(
                p.labelled(("duplicate", i), self.t("cmd.duplicate"))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let mut duplicate = copy.clone();
                        duplicate.slug.clear();
                        duplicate.aliases.clear();
                        this.edit_command(Some(duplicate), w, cx);
                        this.edit().command.as_mut().unwrap().id = None;
                    })),
            );
            if !builtin || c.modified {
                more.push(
                    self.danger(
                        ("remove", i),
                        self.t(if builtin { "cmd.reset" } else { "cmd.delete" }),
                        &confirmation,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.confirm_action(confirmation.clone(), cx) {
                            return;
                        }
                        let commands = &this.engine.assistant.commands;
                        this.library_action(
                            if builtin {
                                commands.reset(&other)
                            } else {
                                commands.delete(&other)
                            },
                            cx,
                        );
                    })),
                );
            }
            let content = row()
                .gap(px(12.))
                .child(
                    div()
                        .w(px(96.))
                        .flex_shrink_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .when(c.enabled, |d| d.text_color(p.text))
                        .child(format!("#{}", c.slug)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .child(c.description.clone()),
                )
                .when(builtin && c.modified, |d| {
                    d.child(div().text_size(px(12.)).child(self.t("cmd.badge_modified")))
                });
            self.library_row(
                i,
                c.id.clone(),
                content,
                &format!("#{}", c.slug),
                c.enabled,
                more,
                move |this, w, cx| this.edit_command(Some(editing.clone()), w, cx),
                move |this, _, cx| {
                    this.library_action(this.engine.assistant.commands.toggle(&id, enable), cx)
                },
                cx,
            )
        };
        let mut custom = vec![];
        let mut builtin = vec![];
        for (i, c) in self.commands.iter().enumerate() {
            if !(c.slug.contains(&q)
                || c.aliases.iter().any(|a| a.contains(&q))
                || c.description.to_lowercase().contains(&q))
            {
                continue;
            }
            let row = row_for(i, c, cx);
            if c.origin == CommandOrigin::Builtin {
                builtin.push(row);
            } else {
                custom.push(row);
            }
        }
        let empty = custom.is_empty() && builtin.is_empty();
        stack()
            .when(self.commands.len() > 8, |v| {
                v.child(self.input("filter", "cmd.filter_label"))
            })
            .when(empty, |v| v.child(self.hint(self.t("help.empty"))))
            .when(!custom.is_empty(), |v| {
                v.child(self.section("cmd.section_custom", custom))
            })
            .when(!builtin.is_empty(), |v| {
                v.child(self.section("cmd.section_builtin", builtin))
            })
            .child(
                self.hint(self.t("cmd.settings_subtitle"))
                    .text_size(px(12.)),
            )
    }

    fn command_editor(&self, command: &SaveCommandInput, cx: &mut Context<Self>) -> Div {
        let options = vec![
            self.toggle(
                "cmd.requires_input",
                self.t("cmd.requires_input_detail"),
                command.requires_input,
                cx,
                |this, _, _| {
                    let c = this.edit().command.as_mut().unwrap();
                    c.requires_input = !c.requires_input;
                },
            ),
            self.toggle(
                "cmd.allow_search",
                self.t("cmd.allow_search_detail"),
                command.web_search == CommandWebSearch::Inherit,
                cx,
                |this, _, _| {
                    let c = this.edit().command.as_mut().unwrap();
                    c.web_search = if c.web_search == CommandWebSearch::Off {
                        CommandWebSearch::Inherit
                    } else {
                        CommandWebSearch::Off
                    };
                },
            ),
            self.toggle(
                "cmd.include_history",
                self.t("cmd.include_history_detail"),
                command.context_mode == ContextMode::Thread,
                cx,
                |this, _, _| {
                    let c = this.edit().command.as_mut().unwrap();
                    c.context_mode = if c.context_mode == ContextMode::Thread {
                        ContextMode::Isolated
                    } else {
                        ContextMode::Thread
                    };
                },
            ),
        ];
        let mut routes = vec![self.option(
            "no-override",
            self.t("cmd.profile_active"),
            "",
            command.profile_id.is_none(),
            cx,
            |this, _, _| this.edit().command.as_mut().unwrap().profile_id = None,
        )];
        routes.extend(self.settings.profiles.iter().enumerate().map(|(i, item)| {
            let id = item.profile.id.clone();
            self.option(
                ("override", i),
                item.profile.name.clone(),
                item.profile.model.clone(),
                command.profile_id.as_ref() == Some(&id),
                cx,
                move |this, _, _| {
                    this.edit().command.as_mut().unwrap().profile_id = Some(id.clone());
                },
            )
        }));
        stack()
            .child(self.field("slug", "cmd.slug_label"))
            .child(self.field("description", "cmd.description_label"))
            .child(self.markdown_field("cmd.prompt_label", "cmd.prompt_helper"))
            .child(self.field("aliases", "cmd.aliases_label"))
            .child(self.field("hint", "cmd.arg_hint_label"))
            .child(self.section("cmd.options_heading", options))
            .child(self.section("cmd.profile_override", routes))
    }

    pub(super) fn markdown_field(&self, label: &'static str, help: &'static str) -> Div {
        column()
            .w_full()
            .flex_shrink_0()
            .gap(px(6.))
            .child(self.label(label))
            .child(
                Textarea::new(self.form().body.as_ref().unwrap())
                    .aria_label(self.t(label))
                    .bg(self.palette.layer)
                    .text_size(px(14.)),
            )
            .child(self.hint(self.t(help)).text_size(px(12.)))
    }

    fn skill_references(&self, skill: &SkillSummary, cx: &mut Context<Self>) -> Div {
        let source = skill.name.clone();
        let rows = skill
            .references
            .iter()
            .enumerate()
            .map(|(i, file)| {
                let (name, reference) = (skill.name.clone(), file.clone());
                let confirmation = format!("ref-{name}-{file}");
                self.entry(
                    file.clone(),
                    "",
                    self.danger(
                        ("ref", i),
                        self.t("skill.reference_remove")
                            .replace("{name}", "")
                            .trim()
                            .to_owned(),
                        &confirmation,
                    )
                    .aria_label(self.t("skill.reference_remove").replace("{name}", file))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.confirm_action(confirmation.clone(), cx) {
                            let skills = &this.engine.assistant.skills;
                            this.library_action(skills.remove_reference(&name, &reference), cx);
                        }
                    })),
                )
            })
            .collect::<Vec<_>>();
        column()
            .w_full()
            .flex_shrink_0()
            .items_start()
            .gap(px(8.))
            .child(if rows.is_empty() {
                self.label("skill.references_heading")
                    .text_color(self.palette.muted)
            } else {
                self.section("skill.references_heading", rows)
            })
            .child(
                self.secondary("add-reference", self.t("native.reference_title"))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.library_files(Files::Reference(source.clone()), w, cx)
                    })),
            )
    }

    pub(super) fn skills_screen(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let f = self.form();
        if let Some((name, _)) = &f.skill {
            let skill = self.skills.iter().find(|s| s.name == *name);
            return self
                .skill_editor(!name.is_empty(), cx)
                .when_some(skill, |v, s| v.child(self.skill_references(s, cx)));
        }
        if self.skills.is_empty() {
            return stack().child(
                column()
                    .w_full()
                    .items_center()
                    .gap(px(10.))
                    .pt(px(64.))
                    .px(px(40.))
                    .text_center()
                    .text_color(p.muted)
                    .child(icon("book-open", 22.))
                    .child(div().max_w(px(320.)).child(self.t("skill.empty"))),
            );
        }
        let q = f.value("filter", cx).to_lowercase();
        let rows = self
            .skills
            .iter()
            .enumerate()
            .filter(|(_, s)| s.name.contains(&q) || s.description.to_lowercase().contains(&q))
            .map(|(i, s)| {
                let name = s.name.clone();
                let (activate, duplicate, export, remove, toggle) = (
                    name.clone(),
                    name.clone(),
                    name.clone(),
                    name.clone(),
                    name.clone(),
                );
                let enable = !s.enabled;
                let confirmation = format!("skill-{remove}");
                let mut more = vec![];
                if s.enabled {
                    more.push(p.labelled(("use-skill", i), self.t("skill.use")).on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.skill = Some(activate.clone());
                            this.references.clear();
                            this.dismiss(w, cx);
                        }),
                    ));
                }
                more.extend([
                    p.labelled(("duplicate-skill", i), self.t("skill.duplicate"))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.edit_skill(Some(&duplicate), true, w, cx)
                        })),
                    p.labelled(("export", i), self.t("skill.export"))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.library_files(Files::ExportSkill(export.clone()), w, cx)
                        })),
                    self.danger(("remove", i), self.t("skill.delete"), &confirmation)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.confirm_action(confirmation.clone(), cx) {
                                let app = &this.engine.assistant;
                                this.library_action(
                                    app.skills
                                        .delete(&remove)
                                        .and_then(|_| app.config.remove_skill_state(&remove)),
                                    cx,
                                );
                            }
                        })),
                ]);
                let content = column()
                    .child(
                        div()
                            .truncate()
                            .when(s.enabled, |d| d.text_color(p.text))
                            .child(s.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .child(s.description.clone()),
                    );
                self.library_row(
                    i,
                    s.name.clone(),
                    content,
                    &s.name,
                    s.enabled,
                    more,
                    move |this, w, cx| this.edit_skill(Some(&name), false, w, cx),
                    move |this, _, cx| {
                        let result = this
                            .engine
                            .assistant
                            .config
                            .set_skill_enabled(&toggle, enable);
                        this.library_action(result, cx)
                    },
                    cx,
                )
            })
            .collect::<Vec<_>>();
        stack()
            .when(self.skills.len() > 8, |v| {
                v.child(self.input("filter", "app.filter_skills"))
            })
            .child(if rows.is_empty() {
                self.hint(self.t("help.empty"))
            } else {
                self.section("", rows)
            })
    }

    fn confirm_action(&mut self, id: String, cx: &mut Context<Self>) -> bool {
        if self.form().confirm.as_ref() == Some(&id) {
            self.edit().confirm = None;
            return true;
        }
        self.edit().confirm = Some(id);
        self.notice = Some(
            self.localized(
                "Press the same button again to confirm this change.",
                "Vuelve a pulsar el mismo botón para confirmar el cambio.",
            )
            .into(),
        );
        cx.notify();
        false
    }
}
