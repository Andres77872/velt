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

    fn fish_key(&mut self, remove: bool, test: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending || (remove && !self.confirm("voice.remove_key_title", cx)) {
            return;
        }
        let key = if remove { None } else { self.form().secret(cx) };
        if test {
            let audio = self.engine.audio.clone();
            let task = self
                .engine
                .runtime
                .spawn(async move { audio.test_key(key.map(|s| s.to_string()), false).await });
            self.complete(task, w, cx, |this, _, _, _| {
                this.notice = Some(this.t("voice.fish_key_tested").into())
            });
        } else {
            if key.is_none() && !remove {
                self.notice = Some(self.t("voice.key_needed").into());
                cx.notify();
                return;
            }
            let temporary = self.form().session_only;
            let app = self.engine.assistant.clone();
            let task = self
                .engine
                .runtime
                .spawn_blocking(move || app.config.save_fish_audio_key(key, temporary));
            self.complete(task, w, cx, move |this, _, w, cx| {
                this.edit().set("key", "", w, cx);
                this.notice = Some(
                    this.t(if remove {
                        "voice.fish_key_removed"
                    } else {
                        "voice.fish_key_saved"
                    })
                    .into(),
                );
            });
        }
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

    pub(super) fn audio_preferences(&self, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        let a = &f.audio;
        let page = f.audio_page;
        let nav = line().children(
            [
                (AudioPage::Key, "Fish Audio"),
                (AudioPage::Dictation, self.t("voice.dictation_section")),
                (AudioPage::Call, self.t("voice.behavior_section")),
                (AudioPage::Output, self.t("voice.output_section")),
                (AudioPage::Devices, self.t("voice.devices_section")),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (opt, name))| {
                self.action(("audio-tab", i), name, opt == page)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.form().audio_page != opt {
                            this.engine.audio.stop_mic_test(&this.engine.host);
                            if this.voice.mode == VoiceMode::ReadAloud
                                && this.voice.turn_id.is_none()
                            {
                                this.engine.audio.stop_speech(&this.engine.host);
                            }
                            this.edit().audio_page = opt;
                            this.notice = None;
                            this.form().scroll.set_offset(Point::default());
                            if opt == AudioPage::Devices {
                                this.load_devices(w, cx);
                            }
                            cx.notify();
                        }
                    }))
            }),
        );
        let view = stack().child(nav);
        let lang_hint = self.localized(
            "Language code such as en or es. Leave blank for automatic detection.",
            "Código de idioma, por ejemplo es o en. Déjalo vacío para la detección automática.",
        );
        match page {
            AudioPage::Key => {
                view.child(self.hint(self.t("voice.audio_policy")))
                    .child(self.field("key", "voice.fish_key"))
                    .child(self.hint(self.status_key(self.settings.fish_audio_key_state)))
                    .child(self.session_option(cx))
                    .child(
                        line()
                            .child(
                                self.action("save-fish", self.t("voice.save_key"), true)
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.fish_key(false, false, w, cx)
                                    })),
                            )
                            .child(
                                self.action("test-fish", self.t("voice.test_key"), false)
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.fish_key(false, true, w, cx)
                                    })),
                            )
                            .when(self.settings.fish_audio_key_state != "missing", |v| {
                                v.child(
                                    self.action("remove-fish", self.t("voice.remove_key"), false)
                                        .text_color(self.palette.bad)
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.fish_key(true, false, w, cx)
                                        })),
                                )
                            }),
                    )
                    .child(self.hint(self.t("voice.fish_key_help")))
            }
            AudioPage::Dictation => view
                .child(self.choices(
                    "voice.dictation_mode",
                    a.dictation_mode,
                    &[
                        (Mode::Toggle, "voice.dictation_mode_toggle"),
                        (Mode::PushToTalk, "voice.dictation_mode_ptt"),
                        (Mode::Hybrid, "voice.dictation_mode_hybrid"),
                        (Mode::AutoStop, "voice.dictation_mode_auto"),
                    ],
                    cx,
                    |this, mode, _, _| this.edit().audio.dictation_mode = mode,
                ))
                .when(a.dictation_mode == Mode::AutoStop, |v| {
                    v.child(self.choices(
                        "voice.dictation_silence",
                        a.dictation_silence_ms,
                        &[
                            (1200, "voice.dictation_silence_fast"),
                            (1800, "voice.dictation_silence_balanced"),
                            (2600, "voice.dictation_silence_relaxed"),
                        ],
                        cx,
                        |this, v, _, _| this.edit().audio.dictation_silence_ms = v,
                    ))
                })
                .child(self.choices(
                    "voice.dictation_shortcut",
                    a.dictation_shortcut,
                    &[
                        (Shortcut::Disabled, "voice.shortcut_off"),
                        (Shortcut::F8, "voice.shortcut_f8"),
                        (Shortcut::RightCtrl, "voice.shortcut_right_ctrl"),
                        (Shortcut::PrimaryShiftV, "voice.shortcut_primary_shift_v"),
                        (
                            Shortcut::PrimaryShiftSpace,
                            "voice.shortcut_primary_shift_space",
                        ),
                        (Shortcut::CtrlSpace, "voice.shortcut_ctrl_space"),
                        (Shortcut::AltSpace, "voice.shortcut_alt_space"),
                    ],
                    cx,
                    |this, v, _, _| this.edit().audio.dictation_shortcut = v,
                ))
                .when(a.dictation_shortcut != Shortcut::Disabled, |v| {
                    let capture = Capture::Dictation(a.dictation_shortcut);
                    let active = self.capture == Some(capture);
                    v.child(
                        line().child(
                            self.action(
                                "test-shortcut",
                                self.t(if active {
                                    "general.shortcut_cancel"
                                } else {
                                    "voice.shortcut_try"
                                }),
                                active,
                            )
                            .on_click(
                                cx.listener(move |this, _, w, cx| {
                                    this.begin_capture(capture, w, cx)
                                }),
                            ),
                        ),
                    )
                })
                .child(self.field("language", "voice.language"))
                .child(self.hint(lang_hint))
                .child(self.check(
                    "voice.dictation_sounds",
                    a.dictation_sounds,
                    cx,
                    |this, _, _| {
                        this.edit().audio.dictation_sounds = !this.form().audio.dictation_sounds
                    },
                ))
                .child(self.check(
                    "voice.auto_send",
                    a.auto_send_dictation,
                    cx,
                    |this, _, _| {
                        this.edit().audio.auto_send_dictation =
                            !this.form().audio.auto_send_dictation
                    },
                )),
            AudioPage::Call => view
                .child(self.choices(
                    "voice.call_engine",
                    a.call_engine,
                    &[
                        (CallEngine::Cascade, "voice.cascade"),
                        (CallEngine::Live3, "voice.live3"),
                    ],
                    cx,
                    |this, v, _, _| this.edit().audio.call_engine = v,
                ))
                .child(self.hint(self.t("voice.live3_hint")))
                .child(self.choices(
                    "voice.voice_call_mode",
                    a.voice_input_mode,
                    &[
                        (VoiceInputMode::HandsFree, "voice.handsfree"),
                        (VoiceInputMode::PushToTalk, "voice.ptt"),
                    ],
                    cx,
                    |this, v, _, _| this.edit().audio.voice_input_mode = v,
                ))
                .child(
                    self.hint(self.t(if a.voice_input_mode == VoiceInputMode::HandsFree {
                        "voice.handsfree_hint"
                    } else {
                        "voice.ptt_hint"
                    })),
                )
                .child(self.check(
                    "voice.echo_cancel",
                    a.echo_cancellation,
                    cx,
                    |this, _, _| {
                        this.edit().audio.echo_cancellation = !this.form().audio.echo_cancellation
                    },
                ))
                .child(self.check("voice.barge_in", a.barge_in, cx, |this, _, _| {
                    this.edit().audio.barge_in = !this.form().audio.barge_in
                }))
                .child(self.check(
                    "voice.stop_on_hide",
                    a.stop_mic_on_hide,
                    cx,
                    |this, _, _| {
                        this.edit().audio.stop_mic_on_hide = !this.form().audio.stop_mic_on_hide
                    },
                ))
                .child(self.hint(self.localized(
                    "Input and echo control changes apply to your next call.",
                    "Los cambios de entrada y cancelación de eco se aplican en la próxima llamada.",
                ))),
            AudioPage::Output => self.output(view, cx),
            AudioPage::Devices => {
                let active = self.engine.voice.lock().unwrap().mic_test;
                let mut view = view.child(
                    line()
                        .child(
                            self.action(
                                "mic-test",
                                self.t(if active {
                                    "voice.mic_test_stop"
                                } else {
                                    "voice.mic_test"
                                }),
                                active,
                            )
                            .on_click(cx.listener(|this, _, w, cx| this.mic_test(w, cx))),
                        )
                        .child(self.meter())
                        .child(
                            self.action(
                                "reload-devices",
                                self.localized("Refresh", "Actualizar"),
                                false,
                            )
                            .on_click(cx.listener(|this, _, w, cx| this.load_devices(w, cx))),
                        ),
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
                    view = view.child(self.heading(k)).child(
                        line().children(
                            std::iter::once((None, self.t("voice.default_device").to_string()))
                                .chain(devices.iter().map(|d| (Some(d.id.clone()), d.name.clone())))
                                .enumerate()
                                .map(|(i, (id, name))| {
                                    self.action((k, i), name, &id == current)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if input {
                                                this.engine.audio.stop_mic_test(&this.engine.host);
                                                this.edit().audio.input_device = id.clone();
                                            } else {
                                                this.edit().audio.output_device = id.clone();
                                            }
                                            cx.notify();
                                        }))
                                }),
                        ),
                    );
                }
                view
            }
        }
    }

    fn output(&self, view: Div, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        let a = &f.audio;
        let mut modes = vec![
            (FishLatency::Balanced, "voice.latency_balanced"),
            (FishLatency::Normal, "voice.latency_normal"),
        ];
        if a.tts_model.supports_low_latency() {
            modes.push((FishLatency::Low, "voice.latency_low"));
        }
        let mut v = view
            .child(self.choices(
                "voice.model",
                a.tts_model,
                &[
                    (FishTtsModel::S3Pro, "voice.model_s3_pro"),
                    (FishTtsModel::Drama3, "voice.model_drama_3"),
                    (FishTtsModel::S3ProFree, "voice.model_s3_pro_free"),
                ],
                cx,
                |this, v, _, _| this.edit().audio.tts_model = v,
            ))
            .child(self.choices(
                "voice.latency",
                a.effective_latency(),
                &modes,
                cx,
                |this, v, _, _| this.edit().audio.tts_latency = v,
            ))
            .child(self.field("voice", "voice.voice_id"))
            .child(self.hint(if a.voice_name.is_empty() {
                self.t("voice.default_voice").to_owned()
            } else {
                a.voice_name.clone()
            }))
            .child(
                line()
                    .child(
                        self.action(
                            "preview-voice",
                            self.t(if self.voice.mode == VoiceMode::ReadAloud {
                                "voice.stop_speaking"
                            } else {
                                "voice.preview"
                            }),
                            true,
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.preview_voice(w, cx))),
                    )
                    .child(
                        self.action("choose-fish", self.t("voice.browse"), f.advanced)
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.edit().advanced = !this.form().advanced;
                                if this.form().advanced && this.form().catalog.is_none() {
                                    this.browse(false, w, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        self.action("clear-voice", self.t("voice.voice_clear"), false)
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.edit().set("voice", "", w, cx);
                                this.edit().audio.voice_id.clear();
                                this.edit().audio.voice_name.clear();
                                cx.notify();
                            })),
                    ),
            );
        if f.advanced {
            v = v.child(self.field("query", "voice.catalog_filter")).child(
                line()
                    .child(self.check("voice.catalog_mine", f.mine, cx, |this, _, _| {
                        this.edit().mine = !this.form().mine
                    }))
                    .child(
                        self.check("voice.catalog_licensed", f.licensed, cx, |this, _, _| {
                            this.edit().licensed = !this.form().licensed
                        }),
                    )
                    .child(
                        self.action("find-voice", self.localized("Search", "Buscar"), true)
                            .on_click(cx.listener(|this, _, w, cx| this.browse(false, w, cx))),
                    ),
            );
            if let Some(page) = &f.catalog {
                v = v
                    .when(page.items.is_empty(), |v| {
                        v.child(self.hint(self.t("voice.catalog_empty")))
                    })
                    .children(page.items.iter().enumerate().map(|(i, voice)| {
                        let voice = voice.clone();
                        self.action(
                            ("voice-item", i),
                            format!("{} · {}", voice.title, voice.languages.join(", ")),
                            a.voice_id == voice.id,
                        )
                        .justify_start()
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let f = this.edit();
                            f.audio.voice_id.clone_from(&voice.id);
                            f.audio.voice_name.clone_from(&voice.title);
                            f.set("voice", &voice.id, w, cx);
                            f.advanced = false;
                            cx.notify();
                        }))
                    }))
                    .when(page.has_more, |v| {
                        v.child(
                            self.action("more-voices", self.t("voice.catalog_more"), true)
                                .on_click(cx.listener(|this, _, w, cx| this.browse(true, w, cx))),
                        )
                    });
            }
        }
        v = v
            .child(self.adjust("voice.speed", a.tts_speed, 0.7, 1.5, cx))
            .child(self.check(
                "voice.expressive_cues",
                a.expressive_cues,
                cx,
                |this, _, _| this.edit().audio.expressive_cues = !this.form().audio.expressive_cues,
            ));
        if a.tts_model.supports_sampling_tuning() {
            v = v
                .child(self.heading("voice.advanced_drama"))
                .child(self.adjust("voice.drama_temp", a.drama_temperature, 0., 1., cx))
                .child(self.adjust("voice.drama_top_p", a.drama_top_p, 0., 1., cx));
        }
        v
    }

    fn adjust(
        &self,
        k: &'static str,
        value: f32,
        min: f32,
        max: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        line()
            .child(self.t(k).replace("{value}", &format!("{value:.2}")))
            .children([-0.05, 0.05].into_iter().enumerate().map(|(i, step)| {
                self.action((k, i), if i == 0 { "−" } else { "+" }, false)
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
            }))
    }
}
