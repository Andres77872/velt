use super::*;
use velt_core::{
    config::{Appearance, TextSize},
    update::{InstallKind, UpdateCapability},
};

impl Panel {
    pub(in crate::panel) fn font_size(&self) -> f32 {
        match self.settings.text_size {
            TextSize::Standard => 15.,
            TextSize::Large => 17.,
            TextSize::Larger => 19.,
        }
    }
    /// Text plus a recorder. The line below shows what the desktop registered.
    fn shortcut_entry(
        &self,
        field: &'static str,
        label: &'static str,
        bound: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let capture = Capture::Global(field);
        let active = self.capture == Some(capture);
        self.entry(
            self.t(label),
            bound,
            row()
                .gap(px(6.))
                .child(div().w(px(170.)).child(self.input(field, label)))
                .child(
                    self.secondary(
                        format!("record-{field}"),
                        self.t(if active {
                            "general.shortcut_cancel"
                        } else {
                            "general.shortcut_record"
                        }),
                    )
                    .h(px(34.))
                    .when(active, |b| {
                        b.bg(self.palette.tint).text_color(self.palette.accent)
                    })
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.begin_capture(capture, w, cx)),
                    ),
                ),
        )
    }

    pub(super) fn general(&self, cx: &mut Context<Self>) -> Div {
        let s = &self.settings;
        let bound = self.engine.shortcuts.status.lock().unwrap().clone();
        let quick = if bound.0.is_empty() {
            format!("{} --show", crate::identity::command())
        } else {
            bound.0
        };
        let call = if bound.1.is_empty() {
            format!("{} --call", crate::identity::command())
        } else {
            bound.1
        };
        let tray = if self.engine.tray_active.load(Ordering::Acquire) {
            self.localized("Tray connected", "Bandeja conectada")
        } else {
            self.localized(
                "No tray host detected. Open Velt with --show.",
                "Sin bandeja disponible. Abre Velt con --show.",
            )
        };
        let interface = vec![
            self.entry(
                self.t("general.language"),
                "",
                self.segments(
                    "language",
                    &s.language,
                    [
                        (Language::English, "English"),
                        (Language::Spanish, "Español"),
                    ],
                    cx,
                    |this, v, w, cx| this.set_language(v, w, cx),
                ),
            ),
            self.entry(
                self.t("general.appearance"),
                "",
                self.segments(
                    "appearance",
                    &s.appearance,
                    [
                        (Appearance::System, "general.appearance_system"),
                        (Appearance::Light, "general.appearance_light"),
                        (Appearance::Dark, "general.appearance_dark"),
                    ],
                    cx,
                    |this, v, _, cx| {
                        let result = this.engine.assistant.config.set_appearance(v);
                        if result.is_ok() {
                            this.palette = Palette::apply(v, cx);
                        }
                        this.preference(result, cx);
                    },
                ),
            ),
            self.entry(
                self.t("general.text_size"),
                "",
                self.segments(
                    "text-size",
                    &s.text_size,
                    [
                        (TextSize::Standard, "general.size_standard"),
                        (TextSize::Large, "general.size_large"),
                        (TextSize::Larger, "general.size_larger"),
                    ],
                    cx,
                    |this, v, _, cx| {
                        let result = this.engine.assistant.config.set_text_size(v);
                        this.preference(result, cx);
                    },
                ),
            ),
            div()
                .px(px(10.))
                .py(px(8.))
                .text_color(self.palette.muted)
                .text_size(px(self.font_size()))
                .child(self.t("general.size_example"))
                .into_any_element(),
        ];
        // Wayland leaves stacking to the desktop, so there the option only
        // stops the panel from hiding.
        let pin = if cfg!(target_os = "linux") && self.window_control.is_none() {
            self.localized(
                "On Wayland this keeps the panel open when it loses focus.",
                "En Wayland mantiene abierto el panel al perder el foco.",
            )
        } else {
            ""
        };
        let window = vec![
            self.toggle(
                "general.always_on_top",
                pin,
                s.always_on_top,
                cx,
                |this, _, cx| {
                    let next = !this.settings.always_on_top;
                    let result = this.engine.assistant.config.set_always_on_top(next);
                    if result.is_ok()
                        && let Some(window_control) = &this.window_control
                    {
                        let _ = window_control.pin(next);
                    }
                    this.preference(result, cx);
                },
            ),
            self.toggle(
                "general.hide_on_blur",
                self.t("general.hide_on_blur_detail"),
                s.hide_on_blur,
                cx,
                |this, _, cx| {
                    let next = !this.settings.hide_on_blur;
                    let result = this.engine.assistant.config.set_hide_on_blur(next);
                    this.preference(result, cx);
                },
            ),
        ];
        let answers = vec![
            self.toggle(
                "general.follow_ups",
                self.t("general.follow_ups_detail"),
                s.follow_ups,
                cx,
                |this, _, cx| {
                    let next = !this.settings.follow_ups;
                    let result = this.engine.assistant.config.set_follow_ups(next);
                    this.preference(result, cx);
                },
            ),
            self.toggle(
                "general.hold_answer",
                self.t("general.hold_answer_detail"),
                s.hold_answer_start,
                cx,
                |this, _, cx| {
                    let next = !this.settings.hold_answer_start;
                    let result = this.engine.assistant.config.set_hold_answer_start(next);
                    this.preference(result, cx);
                },
            ),
            self.toggle(
                "general.notify_hidden",
                self.t("general.notify_detail"),
                s.notify_when_hidden,
                cx,
                |this, _, cx| {
                    let next = !this.settings.notify_when_hidden;
                    let result = this.engine.assistant.config.set_notify_when_hidden(next);
                    this.preference(result, cx);
                },
            ),
        ];
        let shortcuts = vec![
            self.shortcut_entry("quick", "general.shortcut", quick, cx),
            self.shortcut_entry("call", "general.call_shortcut", call, cx),
        ];
        stack()
            .child(self.section("general.interface", interface))
            .child(
                column()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .child(self.section("general.application", window))
                    .child(self.hint(tray).text_size(px(12.))),
            )
            .child(self.section("general.answers", answers))
            .child(self.section("general.shortcuts", shortcuts))
    }

    fn preference(&mut self, result: velt_core::Result<SettingsView>, cx: &mut Context<Self>) {
        match result {
            Ok(settings) => {
                self.settings = settings;
                self.notice = None;
            }
            Err(e) => self.notice = Some(Notice::error(&e.0, self.settings.language)),
        }
        cx.notify();
    }

    pub(super) fn update_preferences(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = self.engine.updates.snapshot();
        let install = self.t(match snapshot.install_kind {
            InstallKind::LinuxDeb => "update.install_deb",
            InstallKind::LinuxAppImage => "update.install_appimage",
            InstallKind::LinuxQuickInstall => "update.install_quick",
            InstallKind::LinuxPortable => "update.install_portable",
            InstallKind::MacOsApp => "update.install_macos",
            InstallKind::WindowsNsis => "update.install_windows_nsis",
            InstallKind::WindowsQuickInstall => "update.install_windows_quick",
            InstallKind::WindowsZip => "update.install_windows_zip",
            InstallKind::WindowsPortable => "update.install_windows_portable",
            InstallKind::Development => "update.install_dev",
            InstallKind::Other => "update.install_other",
        });
        let checking = matches!(snapshot.state, UpdateStatus::Checking);
        let locked = matches!(
            snapshot.state,
            UpdateStatus::Downloading { .. }
                | UpdateStatus::Installing { .. }
                | UpdateStatus::ReadyToRestart { .. }
        );
        let enabled = snapshot.capability != UpdateCapability::DevDisabled;
        let check = row()
            .gap(px(6.))
            .when(enabled && !locked, |d| {
                d.child(
                    self.secondary(
                        "check-update",
                        self.t(if checking {
                            "update.checking"
                        } else {
                            "update.check_now"
                        }),
                    )
                    .on_click(cx.listener(|this, _, _, _| {
                        let updates = this.engine.updates.clone();
                        let events = this.engine.update_events.clone();
                        this.engine.runtime.spawn(async move {
                            updates.check(&events, true).await;
                        });
                    })),
                )
            })
            .when(enabled, |d| {
                d.child(self.palette.labelled("releases", "GitHub").on_click(
                    cx.listener(|this, _, _, cx| cx.open_url(&this.engine.updates.release_url())),
                ))
            });
        let mut panel = stack()
            .child(self.section(
                "",
                vec![
                    self.entry(
                        format!("{} v{}", crate::identity::title(), snapshot.current_version),
                        format!(
                            "{} · {install}",
                            match std::env::consts::OS {
                                "macos" => "macOS",
                                "windows" => "Windows",
                                _ => "Linux",
                            }
                        ),
                        check,
                    ),
                    self.toggle(
                        "update.auto_check",
                        "",
                        self.settings.updates.auto_check,
                        cx,
                        |this, _, cx| {
                            let next = !this.settings.updates.auto_check;
                            let result = this.engine.assistant.config.set_auto_update_check(next);
                            this.preference(result, cx);
                        },
                    ),
                ],
            ))
            .when_some(snapshot.capability_reason, |v, m| {
                v.child(self.hint(m.render(self.settings.language)))
            });
        if snapshot.capability == UpdateCapability::DevDisabled {
            return panel;
        }
        let update = match snapshot.state {
            UpdateStatus::Available { update } => Some(update),
            UpdateStatus::Error {
                message,
                fallback_update,
                ..
            } => {
                panel = panel.child(
                    div()
                        .text_color(self.palette.bad)
                        .child(message.render(self.settings.language)),
                );
                fallback_update
            }
            UpdateStatus::UpToDate => {
                return panel.child(
                    self.hint(self.localized("Velt is up to date.", "Velt está actualizado.")),
                );
            }
            UpdateStatus::Downloading {
                update,
                downloaded_bytes,
                total_bytes,
            } => {
                let value = if let Some(total) = total_bytes.filter(|v| *v > 0) {
                    self.t("update.downloading")
                        .replace("{percent}", &(downloaded_bytes * 100 / total).to_string())
                } else {
                    self.t("update.downloading_bytes").replace(
                        "{downloaded}",
                        &format!("{:.1} MiB", downloaded_bytes as f64 / 1048576.),
                    )
                };
                return panel
                    .child(value.replace("{version}", &update.version))
                    .child(
                        line().child(
                            self.secondary("cancel-download", self.t("app.cancel"))
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.engine.updates.cancel_download();
                                })),
                        ),
                    );
            }
            UpdateStatus::Installing { update } => {
                return panel.child(
                    self.t("update.installing")
                        .replace("{version}", &update.version),
                );
            }
            UpdateStatus::ReadyToRestart { update } => {
                let has_temporary_keys = self.settings.fish_audio_key_state == "session"
                    || self
                        .settings
                        .profiles
                        .iter()
                        .any(|p| p.key_state == "session")
                    || self
                        .settings
                        .search_key_states
                        .values()
                        .any(|state| *state == "session");
                let detail = if has_temporary_keys {
                    "update.restart_keys_detail"
                } else {
                    "update.restart_session_detail"
                };
                return panel
                    .child(
                        self.t("update.ready_detail")
                            .replace("{version}", &update.version),
                    )
                    .child(self.hint(self.t(detail)))
                    .child(
                        line().child(self.primary("restart", self.t("update.restart")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if this.confirm(detail, cx) {
                                    let _ = this.engine.launch.try_send(Launch::Restart);
                                }
                            }),
                        )),
                    );
            }
            _ => None,
        };
        if let Some(update) = update {
            let label = if update.skipped {
                "update.skipped"
            } else if snapshot.capability == UpdateCapability::NotifyOnly {
                "update.available_notify"
            } else {
                "update.available_detail"
            };
            let skip = if update.skipped {
                self.localized("Show again", "Volver a mostrar").to_owned()
            } else {
                self.t("update.skip").replace("{version}", &update.version)
            };
            let next = (!update.skipped).then_some(update.version.clone());
            let download = if snapshot.capability != UpdateCapability::NotifyOnly {
                None
            } else {
                self.engine.updates.download_url(&update.version)
            };
            let guide = match snapshot.install_kind {
                _ if crate::identity::compat() => None,
                InstallKind::MacOsApp => Some((
                    "update.macos_guide_step_install",
                    "update.macos_guide_step_relaunch",
                )),
                InstallKind::WindowsNsis => Some((
                    "update.windows_guide_step_install_nsis",
                    "update.windows_guide_step_relaunch",
                )),
                InstallKind::WindowsZip => Some((
                    "update.windows_guide_step_install_zip",
                    "update.windows_guide_step_relaunch",
                )),
                InstallKind::WindowsPortable => Some((
                    "update.windows_guide_step_install_portable",
                    "update.windows_guide_step_relaunch",
                )),
                InstallKind::WindowsQuickInstall => Some((
                    "update.windows_guide_step_install_quick",
                    "update.windows_guide_step_relaunch",
                )),
                _ => None,
            };
            panel = panel
                .child(self.t(label).replace("{version}", &update.version))
                .child(
                    line()
                        .when_some(download, |row, url| {
                            row.child(
                                self.primary(
                                    "download",
                                    self.t("update.download_github")
                                        .replace("{version}", &update.version),
                                )
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                            )
                        })
                        .when(snapshot.capability == UpdateCapability::SelfUpdate, |row| {
                            row.child(self.primary("install", self.t("update.install")).on_click(
                                cx.listener(|this, _, w, cx| {
                                    if this.pending {
                                        return;
                                    }
                                    let updater = this.engine.updates.clone();
                                    let events = this.engine.update_events.clone();
                                    let task = this
                                        .engine
                                        .runtime
                                        .spawn(async move { updater.install(&events).await });
                                    this.complete(task, w, cx, |_, _, _, _| {});
                                }),
                            ))
                        })
                        .child(self.palette.labelled("skip", skip).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let result = this
                                    .engine
                                    .assistant
                                    .config
                                    .set_skipped_version(next.clone());
                                this.preference(result, cx);
                                this.engine.updates.sync_skipped(&this.engine.update_events);
                            },
                        ))),
                )
                .when_some(guide, |v, (install, relaunch)| {
                    v.child(self.label("update.how_to_upgrade"))
                        .child(self.hint(self.t(install)))
                        .child(self.hint(self.t(relaunch).replace("{version}", &update.version)))
                })
                .when_some(update.manual_command, |v, command| {
                    v.child(self.hint(command.clone())).child(
                        line().child(
                            self.secondary("copy-install", self.t("update.copy_command"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy(command.clone(), cx)
                                })),
                        ),
                    )
                })
                .when(!update.notes.is_empty(), |v| {
                    v.child(self.hint(update.notes))
                });
        }
        panel
    }
}
