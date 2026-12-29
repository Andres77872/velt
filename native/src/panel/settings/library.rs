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
            this.notice = notice;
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
        f.scroll.set_offset(Point::default());
        f.fields["slug"].update(cx, |s, cx| s.focus(w, cx));
        self.notice = None;
        cx.notify();
    }

    fn edit_skill(&mut self, name: Option<&str>, w: &mut Window, cx: &mut Context<Self>) {
        let (source, body) = if let Some(name) = name {
            match self.engine.assistant.skills.read(name, true) {
                Ok(file) => ((name.into(), Some(file.summary.revision)), file.markdown),
                Err(e) => {
                    self.notice = Some(e.0.render(self.settings.language));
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
        let editor = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(7, 18)
                .default_value(body)
        });
        editor.update(cx, |s, cx| s.focus(w, cx));
        f.body = Some(editor);
        f.scroll.set_offset(Point::default());
        self.notice = None;
        cx.notify();
    }

    pub(super) fn save_entry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
                .save(&text, rev.as_deref(), app.config.skill_enabled(name))
                .map(|_| "skill.saved")
        } else {
            return;
        };
        match result {
            Ok(key) => {
                self.reload_library(cx);
                self.settings_tab(self.form().tab, w, cx);
                self.notice = Some(self.t(key).into());
            }
            Err(err) => self.notice = Some(err.0.render(self.settings.language)),
        }
        cx.notify();
    }

    fn library_action(&mut self, res: velt_core::Result<()>, cx: &mut Context<Self>) {
        self.notice = res.err().map(|e| e.0.render(self.settings.language));
        self.reload_library(cx);
    }

    fn back_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.action("back", self.t("cmd.back"), false)
            .on_click(cx.listener(|this, _, w, cx| this.settings_tab(this.form().tab, w, cx)))
    }

    pub(super) fn commands_screen(&self, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        if let Some(command) = &f.command {
            return stack()
                .child(line().child(self.back_button(cx)))
                .child(self.field("slug", "cmd.slug_label"))
                .child(self.field("description", "cmd.description_label"))
                .child(self.field("aliases", "cmd.aliases_label"))
                .child(self.field("hint", "cmd.arg_hint_label"))
                .child(self.t("cmd.prompt_label"))
                .child(
                    Textarea::new(f.body.as_ref().unwrap()).aria_label(self.t("cmd.prompt_label")),
                )
                .child(self.hint(self.t("cmd.prompt_helper")))
                .child(self.check(
                    "cmd.requires_input",
                    command.requires_input,
                    cx,
                    |this, _, _| {
                        let c = this.edit().command.as_mut().unwrap();
                        c.requires_input = !c.requires_input;
                    },
                ))
                .child(self.check(
                    "cmd.allow_search",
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
                ))
                .child(self.check(
                    "cmd.include_history",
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
                ))
                .child(self.t("cmd.profile_override"))
                .child(
                    line()
                        .child(
                            self.action(
                                "no-override",
                                self.t("cmd.profile_active"),
                                command.profile_id.is_none(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit().command.as_mut().unwrap().profile_id = None;
                                cx.notify();
                            })),
                        )
                        .children(self.settings.profiles.iter().enumerate().map(|(i, p)| {
                            let id = p.profile.id.clone();
                            self.action(
                                ("override", i),
                                p.profile.name.clone(),
                                command.profile_id.as_ref() == Some(&id),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.edit().command.as_mut().unwrap().profile_id =
                                        Some(id.clone());
                                    cx.notify();
                                },
                            ))
                        })),
                );
        }
        stack()
            .child(
                line()
                    .child(
                        self.primary("new-command", "cmd.new")
                            .on_click(cx.listener(|this, _, w, cx| this.edit_command(None, w, cx))),
                    )
                    .child(self.action("import", self.t("cmd.import"), false).on_click(
                        cx.listener(|this, _, w, cx| {
                            this.library_files(Files::ImportCommands, w, cx)
                        }),
                    ))
                    .child(self.action("export", self.t("cmd.export"), false).on_click(
                        cx.listener(|this, _, w, cx| {
                            this.library_files(Files::ExportCommands, w, cx)
                        }),
                    )),
            )
            .children(self.commands.iter().enumerate().map(|(i, c)| {
                let editing = c.clone();
                let id = c.id.clone();
                let enable = !c.enabled;
                let other = id.clone();
                let builtin = c.origin == CommandOrigin::Builtin;
                column()
                    .gap(px(6.))
                    .flex_shrink_0()
                    .pt(px(7.))
                    .border_t_1()
                    .border_color(self.palette.border)
                    .child(format!("#{} · {}", c.slug, c.description))
                    .child(
                        line()
                            .child(
                                self.action(("edit", i), self.t("cmd.edit"), false)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.edit_command(Some(editing.clone()), w, cx)
                                    })),
                            )
                            .child(
                                self.action(
                                    ("enable", i),
                                    self.t(if enable { "cmd.enable" } else { "cmd.disable" }),
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.library_action(
                                            this.engine.assistant.commands.toggle(&id, enable),
                                            cx,
                                        )
                                    },
                                )),
                            )
                            .when(!builtin || c.modified, |v| {
                                v.child(
                                    self.action(
                                        ("remove", i),
                                        self.t(if builtin { "cmd.reset" } else { "cmd.delete" }),
                                        false,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if !this.confirm_action(format!("cmd-{other}"), cx) {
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
                                        },
                                    )),
                                )
                            }),
                    )
            }))
    }

    pub(super) fn skills_screen(&self, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        if let Some((name, _)) = &f.skill {
            let skill = self.skills.iter().find(|s| s.name == *name);
            let source = name.clone();
            return stack()
                .child(
                    line()
                        .child(self.back_button(cx))
                        .child(self.t("skill.mode_raw")),
                )
                .child(
                    Textarea::new(f.body.as_ref().unwrap()).aria_label(self.t("skill.body_label")),
                )
                .when_some(skill, |v, s| {
                    v.child(self.heading("skill.references_heading"))
                        .child(
                            line().child(
                                self.action(
                                    "add-reference",
                                    self.t("native.reference_title"),
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |this, _, w, cx| {
                                        this.library_files(Files::Reference(source.clone()), w, cx)
                                    },
                                )),
                            ),
                        )
                        .children(s.references.iter().enumerate().map(|(i, file)| {
                            let name = s.name.clone();
                            let file = file.clone();
                            self.action(("ref", i), format!("×  {file}"), false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.confirm_action(format!("ref-{name}-{file}"), cx) {
                                        this.library_action(
                                            this.engine
                                                .assistant
                                                .skills
                                                .remove_reference(&name, &file),
                                            cx,
                                        );
                                    }
                                }))
                        }))
                });
        }
        stack()
            .child(
                line()
                    .child(
                        self.primary("new-skill", "skill.new")
                            .on_click(cx.listener(|this, _, w, cx| this.edit_skill(None, w, cx))),
                    )
                    .child(
                        self.action("import", self.t("skill.import"), false)
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.library_files(Files::ImportSkill, w, cx)
                            })),
                    ),
            )
            .when(self.skills.is_empty(), |v| {
                v.child(self.hint(self.t("skill.empty")))
            })
            .children(self.skills.iter().enumerate().map(|(i, s)| {
                let name = s.name.clone();
                let toggle = name.clone();
                let export = name.clone();
                let remove = name.clone();
                let enable = !s.enabled;
                column()
                    .gap(px(5.))
                    .flex_shrink_0()
                    .child(s.name.clone())
                    .child(self.hint(s.description.clone()))
                    .child(
                        line()
                            .child(
                                self.action(("edit", i), self.t("skill.edit"), false)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.edit_skill(Some(&name), w, cx)
                                    })),
                            )
                            .child(
                                self.action(
                                    ("toggle", i),
                                    self.t(if enable {
                                        "skill.enable"
                                    } else {
                                        "skill.disable"
                                    }),
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.library_action(
                                            this.engine
                                                .assistant
                                                .config
                                                .set_skill_enabled(&toggle, enable),
                                            cx,
                                        )
                                    },
                                )),
                            )
                            .child(
                                self.action(("export", i), self.t("skill.export"), false)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.library_files(
                                            Files::ExportSkill(export.clone()),
                                            w,
                                            cx,
                                        )
                                    })),
                            )
                            .child(
                                self.action(("remove", i), self.t("skill.delete"), false)
                                    .text_color(self.palette.bad)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.confirm_action(format!("skill-{remove}"), cx) {
                                            let app = &this.engine.assistant;
                                            this.library_action(
                                                app.skills.delete(&remove).and_then(|_| {
                                                    app.config.remove_skill_state(&remove)
                                                }),
                                                cx,
                                            );
                                        }
                                    })),
                            ),
                    )
            }))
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
