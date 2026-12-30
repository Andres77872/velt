use super::*;
use velt_core::audio::{
    CallEngine, DictationMode as Mode, DictationShortcut as Shortcut, FishLatency, FishTtsModel,
    VoiceInputMode,
};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum AudioPage {
    #[default]
    Key,
    Dictation,
    Call,
    Output,
    Devices,
}

impl Panel {
    pub(super) fn load_devices(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let audio = self.engine.audio.clone();
        let id = self.form().fields["key"].entity_id();
        let task = self
            .engine
            .runtime
            .spawn_blocking(move || audio.list_devices());
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if !this
                    .form
                    .as_ref()
                    .is_some_and(|f| f.fields["key"].entity_id() == id)
                {
                    return;
                }
                match result {
                    Ok(Ok(devices)) => this.edit().devices = devices,
                    Ok(Err(e)) if this.form().audio_page == AudioPage::Devices => {
                        this.notice = Some(Notice::error(&e.0, this.settings.language))
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn save_audio(
        &mut self,
        after: Option<Destination>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending {
            return;
        }
        let form = self.form();
        let mut audio = form.audio.clone();
        let id = form.value("voice", cx);
        if audio.voice_id != id {
            audio.voice_name.clear();
        }
        audio.voice_id = id;
        let lang = form.value("language", cx);
        audio.stt_language = (!lang.is_empty()).then_some(lang);
        if let Err(err) = audio.normalize() {
            self.notice = Some(Notice::error(&err.0, self.settings.language));
            cx.notify();
            return;
        }
        let app = self.engine.assistant.clone();
        let key = form.secret(cx);
        let temporary = form.session_only;
        let task = self.engine.runtime.spawn_blocking(move || {
            if let Some(key) = key {
                app.config.save_fish_audio_key(Some(key), temporary)?;
            }
            app.config.save_audio_settings(audio)
        });
        self.complete(task, w, cx, move |this, settings, w, cx| {
            this.engine
                .audio
                .sync_settings(&this.engine.host, &settings.audio);
            this.edit().audio = settings.audio;
            this.edit().set("key", "", w, cx);
            this.edit().checkpoint(cx);
            this.notice = Some(this.t("voice.saved").into());
            if let Some(to) = after {
                this.finish_navigation(to, w, cx);
            }
        });
    }

    fn test_fish_key(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let key = self.form().secret(cx);
        let audio = self.engine.audio.clone();
        let task = self
            .engine
            .runtime
            .spawn(async move { audio.test_key(key.map(|s| s.to_string()), false).await });
        self.complete(task, w, cx, |this, _, _, _| {
            this.notice = Some(this.t("voice.fish_key_tested").into())
        });
    }

    fn remove_fish_key(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.confirm("voice.remove_key_title", cx) {
            return;
        }
        let app = self.engine.assistant.clone();
        let task = self
            .engine
            .runtime
            .spawn_blocking(move || app.config.save_fish_audio_key(None, false));
        self.complete(task, w, cx, move |this, _, w, cx| {
            this.edit().set("key", "", w, cx);
            this.notice = Some(this.t("voice.fish_key_removed").into());
        });
    }

    fn mic_test(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.engine.voice.lock().unwrap().mic_test {
            self.engine.audio.stop_mic_test(&self.engine.host);
            return;
        }
        if self.pending {
            return;
        }
        let device = self.form().audio.input_device.clone();
        let audio = self.engine.audio.clone();
        let host = self.engine.host.clone();
        let meter = self.engine.levels.clone();
        let task = self
            .engine
            .runtime
            .spawn_blocking(move || audio.start_mic_test(&host, device, meter));
        self.complete(task, w, cx, |this, active, _, _| {
            this.engine.voice.lock().unwrap().mic_test =
                active && this.engine.audio.is_mic_active();
        });
    }

    fn preview_voice(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.voice.mode == VoiceMode::ReadAloud {
            self.engine.audio.stop_speech(&self.engine.host);
            return;
        }
        if self.pending {
            return;
        }
        let id = self.form().value("voice", cx);
        let settings = self.form().audio.clone();
        let audio = self.engine.audio.clone();
        let host = self.engine.host.clone();
        let task = self.engine.runtime.spawn(async move {
            audio
                .preview_voice(&host, settings.tts_model, id, settings.tts_speed)
                .await
        });
        self.complete(task, w, cx, |_, _, _, _| {});
    }

    fn browse(&mut self, more: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let f = self.form();
        let query = f.value("query", cx);
        let (mine, licensed) = (f.mine, f.licensed);
        let page = if more {
            f.catalog.as_ref().map_or(1, |p| p.page + 1)
        } else {
            1
        };
        let audio = self.engine.audio.clone();
        let task = self
            .engine
            .runtime
            .spawn(async move { audio.list_voices(query, None, mine, licensed, page).await });
        self.complete(task, w, cx, move |this, mut list, _, _| {
            if more && let Some(mut prev) = this.edit().catalog.take() {
                prev.items.append(&mut list.items);
                list.items = prev.items;
            }
            this.edit().catalog = Some(list);
        });
    }

    /// Stays above the scrolled content so every page is one press away.
    pub(super) fn audio_pages(&self, cx: &mut Context<Self>) -> Div {
        line().child(self.segments(
            "audio-page",
            &self.form().audio_page,
            [
                (AudioPage::Key, "voice.account_short"),
                (AudioPage::Dictation, "voice.dictation_section"),
                (AudioPage::Call, "voice.calls_short"),
                (AudioPage::Output, "voice.output_short"),
                (AudioPage::Devices, "voice.devices_short"),
            ],
            cx,
            |this, page, w, cx| {
                if this.form().audio_page == page {
                    return;
                }
                this.engine.audio.stop_mic_test(&this.engine.host);
                if this.voice.mode == VoiceMode::ReadAloud && this.voice.turn_id.is_none() {
                    this.engine.audio.stop_speech(&this.engine.host);
                }
                this.edit().audio_page = page;
                this.edit().confirm = None;
                this.notice = None;
                this.form().scroll.set_offset(Point::default());
                if page == AudioPage::Devices {
                    this.load_devices(w, cx);
                }
            },
        ))
    }

    pub(super) fn audio_preferences(&self, cx: &mut Context<Self>) -> Div {
        let view = stack();
        match self.form().audio_page {
            AudioPage::Key => self.fish_account(view, cx),
            AudioPage::Dictation => self.dictation(view, cx),
            AudioPage::Call => self.calls(view, cx),
            AudioPage::Output => self.output(view, cx),
            AudioPage::Devices => self.devices(view, cx),
        }
    }

    fn fish_account(&self, view: Div, cx: &mut Context<Self>) -> Div {
        let state = self.settings.fish_audio_key_state;
        view.child(
            column()
                .w_full()
                .flex_shrink_0()
                .gap(px(6.))
                .child(self.field("key", "voice.fish_key"))
                .child(self.hint(self.status_key(state)).text_size(px(12.))),
        )
        .child(self.section("", vec![self.session_option(cx)]))
        .child(
            line()
                .child(
                    self.secondary("test-fish", self.t("voice.test_key"))
                        .on_click(cx.listener(|this, _, w, cx| this.test_fish_key(w, cx))),
                )
                .when(state != "missing", |v| {
                    v.child(
                        self.danger(
                            "remove-fish",
                            self.t("voice.remove_key"),
                            "voice.remove_key_title",
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.remove_fish_key(w, cx))),
                    )
                }),
        )
        .child(self.hint(format!(
            "{} {}",
            self.t("voice.fish_key_help"),
            self.t("voice.audio_policy")
        )))
    }

    fn dictation(&self, view: Div, cx: &mut Context<Self>) -> Div {
        let a = &self.form().audio;
        let modes = [
            (
                Mode::Toggle,
                "voice.dictation_mode_toggle",
                "voice.dictation_mode_toggle_desc",
            ),
            (
                Mode::PushToTalk,
                "voice.dictation_mode_ptt",
                "voice.dictation_mode_ptt_desc",
            ),
            (
                Mode::Hybrid,
                "voice.dictation_mode_hybrid",
                "voice.dictation_mode_hybrid_desc",
            ),
            (
                Mode::AutoStop,
                "voice.dictation_mode_auto",
                "voice.dictation_mode_auto_desc",
            ),
        ]
        .map(|(mode, title, detail)| {
            self.option(
                title,
                self.t(title),
                self.t(detail),
                a.dictation_mode == mode,
                cx,
                move |this, _, _| this.edit().audio.dictation_mode = mode,
            )
        });
        let shortcuts = [
            Shortcut::Disabled,
            Shortcut::F8,
            Shortcut::RightCtrl,
            Shortcut::PrimaryShiftV,
            Shortcut::PrimaryShiftSpace,
            Shortcut::CtrlSpace,
            Shortcut::AltSpace,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, value)| {
            self.option(
                ("dictation-key", i),
                self.key_names(keys::shortcut_name(value, self.settings.language))
                    .join(" + "),
                if value == Shortcut::PrimaryShiftV {
                    self.t("voice.shortcut_paste")
                } else {
                    ""
                },
                a.dictation_shortcut == value,
                cx,
                move |this, _, _| this.edit().audio.dictation_shortcut = value,
            )
        })
        .collect();
        let extras = vec![
            self.toggle(
                "voice.auto_send",
                "",
                a.auto_send_dictation,
                cx,
                |this, _, _| {
                    this.edit().audio.auto_send_dictation = !this.form().audio.auto_send_dictation
                },
            ),
            self.toggle(
                "voice.dictation_sounds",
                "",
                a.dictation_sounds,
                cx,
                |this, _, _| {
                    this.edit().audio.dictation_sounds = !this.form().audio.dictation_sounds
                },
            ),
        ];
        view.child(self.section("voice.dictation_mode", modes.into_iter().collect()))
            .when(a.dictation_mode == Mode::AutoStop, |v| {
                let pauses = [
                    (1200, "voice.dictation_silence_fast"),
                    (1800, "voice.dictation_silence_balanced"),
                    (2600, "voice.dictation_silence_relaxed"),
                ]
                .map(|(pause, title)| {
                    self.option(
                        title,
                        self.t(title),
                        "",
                        a.dictation_silence_ms == pause,
                        cx,
                        move |this, _, _| this.edit().audio.dictation_silence_ms = pause,
                    )
                });
                v.child(self.section("voice.dictation_silence", pauses.into_iter().collect()))
            })
            .child(
                column()
                    .w_full()
                    .flex_shrink_0()
                    .items_start()
                    .gap(px(8.))
                    .child(self.section("voice.dictation_shortcut", shortcuts))
                    .when(a.dictation_shortcut != Shortcut::Disabled, |v| {
                        let capture = Capture::Dictation(a.dictation_shortcut);
                        let active = self.capture == Some(capture);
                        v.child(
                            self.secondary(
                                "test-shortcut",
                                self.t(if active {
                                    "general.shortcut_cancel"
                                } else {
                                    "voice.shortcut_try"
                                }),
                            )
                            .when(active, |b| {
                                b.bg(self.palette.tint).text_color(self.palette.accent)
                            })
                            .on_click(cx.listener(
                                move |this, _, w, cx| this.begin_capture(capture, w, cx),
                            )),
                        )
                    }),
            )
            .child(
                column()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .child(self.field("language", "voice.language"))
                    .child(
                        self.hint(self.localized(
                            "Language code such as en or es. Leave blank for automatic detection.",
                            "Código de idioma, por ejemplo es o en. Déjalo vacío para la detección automática.",
                        ))
                        .text_size(px(12.)),
                    ),
            )
            .child(self.section("", extras))
    }

    fn calls(&self, view: Div, cx: &mut Context<Self>) -> Div {
        let a = &self.form().audio;
        let engines = [
            (CallEngine::Cascade, "voice.cascade", ""),
            (CallEngine::Live3, "voice.live3", self.t("voice.live3_hint")),
        ]
        .map(|(engine, title, detail)| {
            self.option(
                title,
                self.t(title),
                detail,
                a.call_engine == engine,
                cx,
                move |this, _, _| this.edit().audio.call_engine = engine,
            )
        });
        let modes = [
            (
                VoiceInputMode::HandsFree,
                "voice.handsfree",
                "voice.handsfree_hint",
            ),
            (VoiceInputMode::PushToTalk, "voice.ptt", "voice.ptt_hint"),
        ]
        .map(|(mode, title, detail)| {
            self.option(
                title,
                self.t(title),
                self.t(detail),
                a.voice_input_mode == mode,
                cx,
                move |this, _, _| this.edit().audio.voice_input_mode = mode,
            )
        });
        let extras = vec![
            self.toggle("voice.barge_in", "", a.barge_in, cx, |this, _, _| {
                this.edit().audio.barge_in = !this.form().audio.barge_in
            }),
            self.toggle(
                "voice.echo_cancel",
                "",
                a.echo_cancellation,
                cx,
                |this, _, _| {
                    this.edit().audio.echo_cancellation = !this.form().audio.echo_cancellation
                },
            ),
            self.toggle(
                "voice.stop_on_hide",
                "",
                a.stop_mic_on_hide,
                cx,
                |this, _, _| {
                    this.edit().audio.stop_mic_on_hide = !this.form().audio.stop_mic_on_hide
                },
            ),
        ];
        view.child(self.section("voice.call_engine", engines.into_iter().collect()))
            .child(self.section("voice.voice_call_mode", modes.into_iter().collect()))
            .child(
                column()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .child(self.section("", extras))
                    .child(
                        self.hint(self.localized(
                            "Input and echo control changes apply to your next call.",
                            "Los cambios de entrada y cancelación de eco se aplican en la próxima llamada.",
                        ))
                        .text_size(px(12.)),
                    ),
            )
    }

    fn devices(&self, view: Div, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        let a = &f.audio;
        let active = self.engine.voice.lock().unwrap().mic_test;
        let mut view = view.child(
            line()
                .child(
                    self.secondary(
                        "mic-test",
                        self.t(if active {
                            "voice.mic_test_stop"
                        } else {
                            "voice.mic_test"
                        }),
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.mic_test(w, cx))),
                )
                .child(
                    self.palette
                        .labelled("reload-devices", self.localized("Refresh", "Actualizar"))
                        .on_click(cx.listener(|this, _, w, cx| this.load_devices(w, cx))),
                )
                .when(active, |d| d.child(self.meter())),
        );
        for (input, devices, current, k) in [
            (
                true,
                &f.devices.inputs,
                &a.input_device,
                "voice.input_device",
            ),
            (
                false,
                &f.devices.outputs,
                &a.output_device,
                "voice.output_device",
            ),
        ] {
            let rows = std::iter::once((None, self.t("voice.default_device").to_string()))
                .chain(devices.iter().map(|d| (Some(d.id.clone()), d.name.clone())))
                .enumerate()
                .map(|(i, (id, name))| {
                    let selected = &id == current;
                    self.option((k, i), name, "", selected, cx, move |this, _, _| {
                        if input {
                            this.engine.audio.stop_mic_test(&this.engine.host);
                            this.edit().audio.input_device = id.clone();
                        } else {
                            this.edit().audio.output_device = id.clone();
                        }
                    })
                })
                .collect();
            view = view.child(self.section(k, rows));
        }
        view
    }

    fn output(&self, view: Div, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        let a = &f.audio;
        let models = [
            (FishTtsModel::S3Pro, "voice.model_s3_pro"),
            (FishTtsModel::Drama3, "voice.model_drama_3"),
            (FishTtsModel::S3ProFree, "voice.model_s3_pro_free"),
        ]
        .map(|(model, title)| {
            self.option(
                title,
                self.t(title),
                "",
                a.tts_model == model,
                cx,
                move |this, _, _| this.edit().audio.tts_model = model,
            )
        });
        let mut latency = vec![
            (FishLatency::Balanced, "voice.latency_balanced"),
            (FishLatency::Normal, "voice.latency_normal"),
        ];
        if a.tts_model.supports_low_latency() {
            latency.push((FishLatency::Low, "voice.latency_low"));
        }
        let latency = latency
            .into_iter()
            .map(|(value, title)| {
                self.option(
                    title,
                    self.t(title),
                    "",
                    a.effective_latency() == value,
                    cx,
                    move |this, _, _| this.edit().audio.tts_latency = value,
                )
            })
            .collect();
        let playing = self.voice.mode == VoiceMode::ReadAloud;
        let voice = self.entry(
            if a.voice_name.is_empty() {
                self.t("voice.default_voice").to_owned()
            } else {
                a.voice_name.clone()
            },
            "",
            row()
                .gap(px(6.))
                .child(
                    self.secondary(
                        "preview-voice",
                        self.t(if playing {
                            "voice.stop_speaking"
                        } else {
                            "voice.preview"
                        }),
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.preview_voice(w, cx))),
                )
                .child(
                    self.secondary("choose-fish", self.t("voice.browse"))
                        .aria_expanded(f.advanced)
                        .when(f.advanced, |b| {
                            b.bg(self.palette.tint).text_color(self.palette.accent)
                        })
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.edit().advanced = !this.form().advanced;
                            if this.form().advanced && this.form().catalog.is_none() {
                                this.browse(false, w, cx);
                            }
                            cx.notify();
                        })),
                ),
        );
        let mut picker = column()
            .w_full()
            .flex_shrink_0()
            .gap(px(8.))
            .child(self.section("tab.voice", vec![voice]));
        if f.advanced {
            picker = picker.child(self.voice_catalog(cx));
        }
        let mut tuning = vec![
            self.stepper("voice.speed", a.tts_speed, 0.7, 1.5, cx),
            self.toggle(
                "voice.expressive_cues",
                "",
                a.expressive_cues,
                cx,
                |this, _, _| this.edit().audio.expressive_cues = !this.form().audio.expressive_cues,
            ),
        ];
        if a.tts_model.supports_sampling_tuning() {
            tuning.push(self.stepper("voice.drama_temp", a.drama_temperature, 0., 1., cx));
            tuning.push(self.stepper("voice.drama_top_p", a.drama_top_p, 0., 1., cx));
        }
        view.child(picker)
            .child(self.section("", tuning))
            .child(self.section("voice.model", models.into_iter().collect()))
            .child(self.section("voice.latency", latency))
            .child(
                column()
                    .w_full()
                    .flex_shrink_0()
                    .items_start()
                    .gap(px(6.))
                    .child(self.field("voice", "voice.voice_id"))
                    .when(!f.value("voice", cx).is_empty(), |v| {
                        v.child(
                            self.palette
                                .labelled("clear-voice", self.t("voice.voice_clear"))
                                .ml(px(-10.))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.edit().set("voice", "", w, cx);
                                    this.edit().audio.voice_id.clear();
                                    this.edit().audio.voice_name.clear();
                                    cx.notify();
                                })),
                        )
                    }),
            )
    }

    fn voice_catalog(&self, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        let mut rows = vec![
            row()
                .w_full()
                .p(px(6.))
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.input("query", "voice.catalog_filter")),
                )
                .child(
                    self.secondary("find-voice", self.localized("Search", "Buscar"))
                        .h(px(34.))
                        .on_click(cx.listener(|this, _, w, cx| this.browse(false, w, cx))),
                )
                .into_any_element(),
            self.toggle("voice.catalog_mine", "", f.mine, cx, |this, _, _| {
                this.edit().mine = !this.form().mine
            }),
            self.toggle(
                "voice.catalog_licensed",
                "",
                f.licensed,
                cx,
                |this, _, _| this.edit().licensed = !this.form().licensed,
            ),
        ];
        if let Some(page) = &f.catalog {
            if page.items.is_empty() {
                rows.push(
                    self.hint(self.t("voice.catalog_empty"))
                        .p(px(10.))
                        .into_any_element(),
                );
            }
            rows.extend(page.items.iter().enumerate().map(|(i, voice)| {
                let selected = f.audio.voice_id == voice.id;
                let voice = voice.clone();
                self.option(
                    ("voice-item", i),
                    voice.title.clone(),
                    voice.languages.join(", "),
                    selected,
                    cx,
                    move |this, w, cx| {
                        let f = this.edit();
                        f.audio.voice_id.clone_from(&voice.id);
                        f.audio.voice_name.clone_from(&voice.title);
                        f.set("voice", &voice.id, w, cx);
                        f.advanced = false;
                    },
                )
            }));
            if page.has_more {
                rows.push(
                    self.palette
                        .labelled("more-voices", self.t("voice.catalog_more"))
                        .w_full()
                        .on_click(cx.listener(|this, _, w, cx| this.browse(true, w, cx)))
                        .into_any_element(),
                );
            }
        }
        self.section("", rows)
    }

    fn stepper(
        &self,
        k: &'static str,
        value: f32,
        min: f32,
        max: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = self.t(k).replace("{value}", &format!("{value:.2}"));
        let buttons = row().gap(px(4.)).children(
            [(-0.05, "minus"), (0.05, "plus")]
                .into_iter()
                .enumerate()
                .map(|(i, (step, glyph))| {
                    self.palette
                        .button(
                            (k, i),
                            format!("{label} {}", if step < 0. { "−" } else { "+" }),
                        )
                        .bg(self.palette.raised)
                        .child(icon(glyph, 15.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let a = &mut this.edit().audio;
                            let target = match k {
                                "voice.speed" => &mut a.tts_speed,
                                "voice.drama_temp" => &mut a.drama_temperature,
                                _ => &mut a.drama_top_p,
                            };
                            *target = (*target + step).clamp(min, max);
                            cx.notify();
                        }))
                }),
        );
        self.entry(label, "", buttons)
    }
}
