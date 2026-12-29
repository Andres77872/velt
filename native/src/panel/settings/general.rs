use super::*;
use velt_core::{
    config::{Appearance, TextSize},
    update::UpdateCapability,
};

impl Panel {
    pub(in crate::panel) fn font_size(&self) -> f32 {
        match self.settings.text_size {
            TextSize::Standard => 15.,
            TextSize::Large => 17.,
            TextSize::Larger => 19.,
        }
    }
    pub(super) fn general(&self, cx: &mut Context<Self>) -> Div {
        let s = &self.settings;
        let bound = self.engine.shortcuts.status.lock().unwrap().clone();
        let quick = if bound.0.is_empty() {
            "velt-gpui --show"
        } else {
            &bound.0
        };
        let call = if bound.1.is_empty() {
            "velt-gpui --call"
        } else {
            &bound.1
        };
        let tray = if self.engine.tray_active.load(Ordering::Acquire) {
            self.localized("Tray connected", "Bandeja conectada")
        } else {
            self.localized(
                "No tray host detected. Open Velt with --show.",
                "Sin bandeja disponible. Abre Velt con --show.",
            )
        };
        stack()
            .child(
                line()
                    .child(self.t("general.language"))
                    .child(self.language(cx)),
            )
            .child(self.choices(
                "general.appearance",
                s.appearance,
                &[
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
            ))
            .child(self.choices(
                "general.text_size",
                s.text_size,
                &[
                    (TextSize::Standard, "general.size_standard"),
                    (TextSize::Large, "general.size_large"),
                    (TextSize::Larger, "general.size_larger"),
                ],
                cx,
                |this, v, _, cx| {
                    this.saved(
                        this.engine.assistant.config.set_text_size(v),
                        "general.size_applied",
                        cx,
                    )
                },
            ))
            .child(
                div()
                    .text_size(px(self.font_size()))
                    .child(self.t("general.size_example")),
            )
            .child(self.heading("general.application"))
            .child(self.check(
                "general.always_on_top",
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
            ))
            .when(
                cfg!(target_os = "linux") && self.window_control.is_none(),
                |v| {
                    v.child(self.hint(self.localized(
                        "On Wayland this keeps the panel open when it loses focus.",
                        "En Wayland mantiene abierto el panel al perder el foco.",
                    )))
                },
            )
            .child(
                self.check("general.hide_on_blur", s.hide_on_blur, cx, |this, _, cx| {
                    this.preference(
                        this.engine
                            .assistant
                            .config
                            .set_hide_on_blur(!this.settings.hide_on_blur),
                        cx,
                    )
                }),
            )
            .child(self.hint(tray))
            .child(self.heading("general.answers"))
            .child(
                self.check("general.follow_ups", s.follow_ups, cx, |this, _, cx| {
                    this.preference(
                        this.engine
                            .assistant
                            .config
                            .set_follow_ups(!this.settings.follow_ups),
                        cx,
                    )
                }),
            )
            .child(self.hint(self.t("general.follow_ups_detail")))
            .child(self.check(
                "general.notify_hidden",
                s.notify_when_hidden,
                cx,
                |this, _, cx| {
                    this.preference(
                        this.engine
                            .assistant
                            .config
                            .set_notify_when_hidden(!this.settings.notify_when_hidden),
                        cx,
                    )
                },
            ))
            .child(self.check(
                "general.hold_answer",
                s.hold_answer_start,
                cx,
                |this, _, cx| {
                    this.preference(
                        this.engine
                            .assistant
                            .config
                            .set_hold_answer_start(!this.settings.hold_answer_start),
                        cx,
                    )
                },
            ))
            .child(self.heading("general.shortcuts"))
            .child(self.field("quick", "general.shortcut"))
            .child(self.hint(quick.to_string()))
            .child(self.field("call", "general.call_shortcut"))
            .child(self.hint(call.to_string()))
            .child(
                line().child(
                    self.action("apply-keys", self.t("general.shortcut_save"), true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let f = this.form();
                            let result = this.engine.shortcuts.save(
                                &this.engine.assistant.config,
                                f.value("quick", cx),
                                f.value("call", cx),
                            );
                            this.saved(
                                result.map(|_| this.engine.assistant.config.view()),
                                "general.shortcut_saved",
                                cx,
                            );
                        })),
                ),
            )
    }

    fn preference(&mut self, result: velt_core::Result<SettingsView>, cx: &mut Context<Self>) {
        match result {
            Ok(settings) => {
                self.settings = settings;
                self.notice = None;
            }
            Err(e) => self.notice = Some(e.0.render(self.settings.language)),
        }
        cx.notify();
    }

    pub(super) fn update_preferences(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = self.engine.updates.snapshot();
        let mut panel = stack()
            .child(self.heading("update.section"))
            .child(self.hint(format!(
                "Velt · GPUI v{} · {}",
                snapshot.current_version,
                match std::env::consts::OS {
                    "macos" => "macOS",
                    "windows" => "Windows",
                    _ => "Linux",
                }
            )))
            .when_some(snapshot.capability_reason, |v, m| {
                v.child(self.hint(m.render(self.settings.language)))
            })
            .child(self.check(
                "update.auto_check",
                self.settings.updates.auto_check,
                cx,
                |this, _, cx| {
                    this.saved(
                        this.engine
                            .assistant
                            .config
                            .set_auto_update_check(!this.settings.updates.auto_check),
                        "update.auto_check_saved",
                        cx,
                    );
                },
            ));
        if snapshot.capability == UpdateCapability::DevDisabled {
            return panel;
        }
        let checking = matches!(snapshot.state, UpdateStatus::Checking);
        let locked = matches!(
            snapshot.state,
            UpdateStatus::Downloading { .. }
                | UpdateStatus::Installing { .. }
                | UpdateStatus::ReadyToRestart { .. }
        );
        panel = panel.child(
            line()
                .when(!locked, |row| {
                    row.child(
                        self.action(
                            "check-update",
                            self.t(if checking {
                                "update.checking"
                            } else {
                                "update.check_now"
                            }),
                            true,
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
                .child(self.action("releases", "GitHub", false).on_click(
                    cx.listener(|this, _, _, cx| cx.open_url(&this.engine.updates.release_url())),
                )),
        );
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
                return panel.child(self.hint(self.localized(
                    "No newer GPUI build is available.",
                    "No hay una versión de GPUI más reciente.",
                )));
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
                            self.action("cancel-download", self.t("app.cancel"), false)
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
                return panel
                    .child(
                        self.t("update.ready_detail")
                            .replace("{version}", &update.version),
                    )
                    .child(self.hint(self.t("update.restart_session_detail")))
                    .child(
                        line().child(self.primary("restart", "update.restart").on_click(
                            cx.listener(|this, _, _, cx| {
                                if this.confirm("update.restart_session_detail", cx) {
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
            } else {
                "update.available_detail"
            };
            let skip = if update.skipped {
                self.localized("Show again", "Volver a mostrar").to_owned()
            } else {
                self.t("update.skip").replace("{version}", &update.version)
            };
            let next = (!update.skipped).then_some(update.version.clone());
            let download = velt_desktop::updater::gpui_download_url(&update.version)
                .filter(|_| snapshot.capability == UpdateCapability::NotifyOnly);
            panel = panel
                .child(self.t(label).replace("{version}", &update.version))
                .child(
                    line()
                        .when_some(download, |row, url| {
                            row.child(
                                self.action(
                                    "download-gpui",
                                    self.t("update.download_github")
                                        .replace("{version}", &update.version),
                                    true,
                                )
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                            )
                        })
                        .when(snapshot.capability == UpdateCapability::SelfUpdate, |row| {
                            row.child(self.primary("install", "update.install").on_click(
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
                        .child(self.action("skip", skip, false).on_click(cx.listener(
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
                .when(!update.notes.is_empty(), |v| {
                    v.child(self.hint(update.notes))
                });
        }
        panel
    }
}
