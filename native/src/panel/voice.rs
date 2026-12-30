use super::*;
use std::time::Instant;
use velt_core::{
    Error,
    audio::{CallEngine, DictationMode, DictationResult, DictationShortcut, VoiceInputMode},
    config::Auth,
};

// Preserve the tap, hold and post-roll thresholds of the desktop client.
const MIN_HOLD: Duration = Duration::from_millis(220);
const HYBRID_HOLD: Duration = Duration::from_millis(300);
const POST_ROLL: u32 = 280;

#[derive(Default)]
pub(super) struct Interaction {
    started: Option<Instant>,
    held: Option<Instant>,
    key: Option<String>,
    call_key: Option<String>,
    pointer: bool,
    connecting: bool,
    starting: bool,
    deferred: Option<bool>,
    transcript: bool,
    expanded: Option<Size<Pixels>>,
}

impl Interaction {
    pub(super) fn capturing(&self) -> bool {
        self.starting || self.connecting
    }
}

impl Panel {
    pub(super) fn activate(&mut self, launch: Launch, w: &mut Window, cx: &mut Context<Self>) {
        self.sync_voice(w, cx);
        match launch {
            Launch::Call => self.start_call(w, cx),
            Launch::Settings => self.settings_tab(Tab::Connections, w, cx),
            Launch::Updates => self.settings_tab(Tab::Updates, w, cx),
            _ if self.voice.mode == VoiceMode::Call => self.voice_focus.focus(w, cx),
            _ => {}
        }
    }

    pub(super) fn sync_voice(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let prior = self.voice.mode;
        self.voice = self.engine.audio.snapshot();
        let (notice, dictation) = {
            let mut state = self.engine.voice.lock().unwrap();
            (
                state.notice.take(),
                if self.hidden {
                    None
                } else {
                    state.dictated.take()
                },
            )
        };
        if let Some(message) = notice {
            self.notice = Some(Notice::error(&message, self.settings.language));
        }
        if matches!(prior, VoiceMode::Call | VoiceMode::Dictation) && self.voice.mode != prior {
            self.speech.key = None;
            self.speech.pointer = false;
            self.speech.transcript = false;
            if self.menu.is_none() {
                self.focus(w, cx);
            }
        }
        if self.voice.mode == VoiceMode::Call && prior != VoiceMode::Call && self.menu.is_none() {
            self.voice_focus.focus(w, cx);
        }
        if self.voice.mode == VoiceMode::Dictation && self.speech.started.is_none() {
            self.speech.started = Some(Instant::now());
        } else if self.voice.mode != VoiceMode::Dictation && !self.speech.starting {
            self.speech.started = None;
            self.speech.held = None;
        }
        self.size_call(w);
        if let Some(result) = dictation {
            self.accept_dictation(result, w, cx);
        }
        cx.notify();
    }

    fn accept_dictation(
        &mut self,
        result: DictationResult,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if result.cancelled || result.text.trim().is_empty() {
            self.focus(w, cx);
            return;
        }
        let mut text = self.text(cx);
        let range = self.input.read(cx).selected_range();
        let prefix = if range.start > 0 && !text[..range.start].ends_with(char::is_whitespace) {
            " "
        } else {
            ""
        };
        let suffix =
            if range.end < text.len() && !text[range.end..].starts_with(char::is_whitespace) {
                " "
            } else {
                ""
            };
        let insert = format!("{prefix}{}{suffix}", result.text.trim());
        let end = range.start + insert.len();
        text.replace_range(range, &insert);
        self.set_text(text, w, cx);
        self.input
            .update(cx, |field, cx| field.set_selected_range(end..end, cx));
        if result.auto_send && !self.hidden && self.can_send(cx) {
            self.request(Request::Ask, w, cx);
        }
    }

    fn voice_available(
        &mut self,
        need_profile: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if need_profile
            && self
                .profile()
                .is_none_or(|p| p.key_state == "missing" && p.profile.auth != Auth::None)
        {
            self.settings_tab(Tab::Connections, w, cx);
            self.notice = Some(self.t("error.key_required").into());
            return false;
        }
        if self.settings.fish_audio_key_state == "missing" {
            self.settings_tab(Tab::Voice, w, cx);
            self.notice = Some(self.t("voice.key_needed").into());
            return false;
        }
        self.notice = None;
        true
    }

    pub(super) fn start_call(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.voice.mode == VoiceMode::Call || self.speech.connecting {
            self.dismiss(w, cx);
            self.voice_focus.focus(w, cx);
            return;
        }
        if self.busy
            || self.session.active_id.is_some()
            || self.voice.mode != VoiceMode::Idle
            || self.speech.starting
        {
            self.notice = Some(self.t("error.voice_busy").into());
            cx.notify();
            return;
        }
        if !self.voice_available(true, w, cx) {
            return;
        }
        self.dismiss(w, cx);
        self.expand(w, cx);
        self.reading = false;
        self.speech.connecting = true;
        self.voice_focus.focus(w, cx);
        let id = self.settings.selected_profile.clone();
        let audio = self.engine.audio.clone();
        let host = self.engine.host.clone();
        let levels = self.engine.levels.clone();
        let task = self
            .engine
            .runtime
            .spawn(async move { audio.start_voice_call(&host, id, levels).await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|_| Err(Error::message("error.worker")));
            let _ = this.update_in(cx, |this, w, cx| {
                this.speech.connecting = false;
                if let Err(e) = result {
                    this.notice = Some(Notice::error(&e.0, this.settings.language));
                }
                this.sync_voice(w, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn speak(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.voice.mode == VoiceMode::ReadAloud && self.voice.turn_id.as_ref() == Some(&id) {
            self.engine.audio.toggle_speech_pause(&self.engine.host);
            return;
        }
        if !self.voice_available(false, w, cx) {
            return;
        }
        self.reading = false;
        let audio = self.engine.audio.clone();
        let host = self.engine.host.clone();
        let levels = self.engine.levels.clone();
        let task = self
            .engine
            .runtime
            .spawn(async move { audio.speak_turn(&host, id, levels).await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|_| Err(Error::message("error.worker")));
            let _ = this.update_in(cx, |this, w, cx| {
                if let Err(e) = result {
                    this.notice = Some(Notice::error(&e.0, this.settings.language));
                }
                this.sync_voice(w, cx);
            });
        })
        .detach();
    }

    fn begin_dictation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.voice.mode == VoiceMode::Dictation {
            if self.voice.phase == VoicePhase::Recording {
                self.finish_dictation(false, false, w, cx);
            }
            return;
        }
        if self.speech.capturing()
            || self.voice.mode == VoiceMode::Call
            || !self.voice_available(false, w, cx)
        {
            return;
        }
        self.expand(w, cx);
        self.reading = false;
        // The editor is replaced by the meter. Keep the key-up dispatch path
        // alive across that frame, including when the user holds a PTT key.
        self.voice_focus.focus(w, cx);
        self.speech.starting = true;
        let mode = self.settings.audio.dictation_mode;
        self.speech.started = Some(Instant::now());
        self.speech.held =
            matches!(mode, DictationMode::PushToTalk | DictationMode::Hybrid).then(Instant::now);
        let host = self.engine.host.clone();
        let audio = self.engine.audio.clone();
        let levels = self.engine.levels.clone();
        let task = self
            .engine
            .runtime
            .spawn_blocking(move || audio.start_dictation(&host, levels, Some(mode)));
        cx.spawn_in(w, async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|_| Err(Error::message("error.worker")));
            let _ = this.update_in(cx, |this, w, cx| {
                this.speech.starting = false;
                let deferred = this.speech.deferred.take();
                if let Err(err) = result {
                    this.speech.key = None;
                    this.focus(w, cx);
                    this.notice = Some(Notice::error(&err.0, this.settings.language));
                } else if let Some(cancel) = deferred {
                    this.finish_dictation(cancel, true, w, cx);
                }
                this.sync_voice(w, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_dictation(
        &mut self,
        cancel: bool,
        hold: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.speech.held = None;
        if self.speech.starting {
            self.speech.deferred = Some(cancel);
            return;
        }
        let audio = self.engine.audio.clone();
        let host = self.engine.host.clone();
        let state = self.engine.voice.clone();
        let wake = self.engine.refresh.clone();
        self.engine.runtime.spawn(async move {
            let result = audio
                .stop_dictation(
                    &host,
                    cancel,
                    hold.then_some(POST_ROLL),
                    Some(hold && cancel),
                )
                .await;
            let mut ui = state.lock().unwrap();
            match result {
                Ok(value) if !value.cancelled => ui.dictated = Some(value),
                Ok(_) => {}
                Err(err) => ui.notice = Some(err.0),
            }
            let _ = wake.try_send(());
        });
        self.focus(w, cx);
        cx.notify();
    }

    pub(super) fn release_pointer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.speech.pointer {
            self.release_voice(false, w, cx);
        }
    }

    pub(super) fn release_voice(&mut self, blur: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.speech.pointer = false;
        self.speech.key = None;
        self.speech.call_key = None;
        if self.voice.mode == VoiceMode::Call && self.voice.input_mode == VoiceInputMode::PushToTalk
        {
            self.engine.audio.voice_ptt_release(&self.engine.host);
        }
        if let Some(held) = self.speech.held.take() {
            let duration = held.elapsed();
            if !blur
                && self.settings.audio.dictation_mode == DictationMode::Hybrid
                && duration < HYBRID_HOLD
            {
                return;
            }
            self.finish_dictation(blur || duration < MIN_HOLD, true, w, cx);
        }
    }

    pub(super) fn voice_key_up(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        if self.speech.call_key.as_deref() == Some(k.key.as_str()) {
            self.speech.call_key = None;
        }
        if self.speech.key.as_deref() == Some(k.key.as_str()) {
            self.release_voice(false, w, cx);
        }
    }

    pub(super) fn control_changed(&mut self, m: Modifiers, w: &mut Window, cx: &mut Context<Self>) {
        if !m.control {
            if self.speech.key.as_deref() == Some("right-ctrl") {
                self.release_voice(false, w, cx);
            }
            return;
        }
        if !w.is_window_active()
            || m.alt
            || m.shift
            || m.platform
            || self.help.is_some()
            || self.review.is_some()
            || self.preview.is_some()
        {
            return;
        }
        let test = self.capture == Some(Capture::Dictation(DictationShortcut::RightCtrl));
        let configured = self.menu.is_none()
            && self.settings.audio.dictation_shortcut == DictationShortcut::RightCtrl;
        if (test || configured) && self.speech.key.is_none() && crate::right_ctrl::pressed(w) {
            if test {
                self.shortcut_detected();
            } else {
                self.speech.key = Some("right-ctrl".into());
                self.begin_dictation(w, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn voice_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = k.key.as_str();
        let ctrl = k.modifiers.control || (cfg!(target_os = "macos") && k.modifiers.platform);
        let alt = k.modifiers.alt;
        let shift = k.modifiers.shift;
        if self.speech.key.as_deref() == Some("right-ctrl") && key != "escape" {
            self.release_voice(true, w, cx);
        }
        if ctrl
            && shift
            && !alt
            && (key == "l" || (key == "m" && self.voice.mode == VoiceMode::Call))
        {
            if self.speech.call_key.is_none() {
                self.speech.call_key = Some(key.into());
                if key == "m" {
                    self.engine
                        .audio
                        .set_voice_mute(&self.engine.host, !self.voice.muted);
                } else if self.voice.mode == VoiceMode::Call {
                    self.engine.audio.stop_voice_call(&self.engine.host);
                } else if self.voice.mode == VoiceMode::Idle && self.session.active_id.is_none() {
                    self.start_call(w, cx);
                }
            }
            return true;
        }
        if self.voice.mode == VoiceMode::Call {
            if ctrl && key == "j" {
                self.toggle_transcript(w, cx);
                return true;
            }
            if key == "space"
                && !k.modifiers.modified()
                && self.voice.input_mode == VoiceInputMode::PushToTalk
            {
                if self.speech.key.is_none() {
                    self.speech.key = Some(key.into());
                    self.engine.audio.voice_ptt_press(&self.engine.host);
                }
                return true;
            }
            if ctrl && key == "." {
                self.engine.audio.interrupt_voice(&self.engine.host);
                return true;
            }
            if key == "escape" {
                self.engine.audio.stop_voice_call(&self.engine.host);
                return true;
            }
        }
        if key == "escape" && (self.voice.mode == VoiceMode::Dictation || self.speech.starting) {
            self.finish_dictation(true, false, w, cx);
            return true;
        }
        if (key == "escape" || (ctrl && key == ".")) && self.voice.mode == VoiceMode::ReadAloud {
            self.engine.audio.stop_speech(&self.engine.host);
            return true;
        }
        if self.voice.mode == VoiceMode::Dictation && key == "enter" {
            if self.voice.phase == VoicePhase::Recording {
                self.finish_dictation(false, false, w, cx);
            }
            return true;
        }
        if keys::shortcut_matches(self.settings.audio.dictation_shortcut, k) {
            if self.speech.key.is_none() {
                self.speech.key = Some(key.into());
                self.begin_dictation(w, cx);
            }
            return true;
        }
        false
    }

    pub(super) fn cycle_dictation(&mut self, cx: &mut Context<Self>) {
        let mut audio = self.settings.audio.clone();
        audio.dictation_mode = match audio.dictation_mode {
            DictationMode::Toggle => DictationMode::PushToTalk,
            DictationMode::PushToTalk => DictationMode::Hybrid,
            DictationMode::Hybrid => DictationMode::AutoStop,
            DictationMode::AutoStop => DictationMode::Toggle,
        };
        match self.engine.assistant.config.save_audio_settings(audio) {
            Ok(s) => {
                self.engine.audio.sync_settings(&self.engine.host, &s.audio);
                self.settings = s;
            }
            Err(e) => self.notice = Some(Notice::error(&e.0, self.settings.language)),
        }
        cx.notify();
    }

    pub(super) fn mic_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.palette
            .button("mic", self.t("voice.dictate"))
            .rounded_full()
            .child(icon("mic", 16.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    this.speech.pointer = true;
                    this.begin_dictation(w, cx);
                }),
            )
    }

    pub(super) fn meter(&self) -> Div {
        let m = self.engine.voice.lock().unwrap().meter;
        let ink = if m[1] > 0 {
            self.palette.ok
        } else {
            self.palette.accent
        };
        row()
            .h(px(34.))
            .gap(px(3.))
            .justify_center()
            .children(m[4..].iter().map(|v| {
                div()
                    .w(px(4.))
                    .h(px(4. + 27. * f32::from(*v) / 255.))
                    .rounded_full()
                    .bg(ink)
            }))
    }

    pub(super) fn dictation_bar(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let elapsed = self.speech.started.map_or(0, |v| v.elapsed().as_secs());
        let recording = self.voice.phase == VoicePhase::Recording;
        let label = self.t(if recording {
            "voice.state_recording"
        } else if self.speech.starting {
            "voice.loading"
        } else {
            "voice.state_transcribing"
        });
        row()
            .bg(p.glass)
            .w_full()
            .rounded(px(18.))
            .border_1()
            .border_color(p.control)
            .p(px(9.))
            .gap(px(8.))
            .flex_wrap()
            .child(div().size(px(9.)).rounded_full().bg(p.bad))
            .child(format!("{}:{:02}", elapsed / 60, elapsed % 60))
            .child(self.meter())
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child(label),
            )
            .child(
                p.button("cancel-dict", self.t("voice.dictate_cancel"))
                    .px(px(8.))
                    .child(self.t("app.cancel"))
                    .on_click(
                        cx.listener(|this, _, w, cx| this.finish_dictation(true, false, w, cx)),
                    ),
            )
            .when(recording, |bar| {
                bar.child(
                    p.button("use-dict", self.t("voice.dictate_stop"))
                        .bg(p.primary)
                        .text_color(p.ink)
                        .px(px(9.))
                        .child(icon("check", 16.))
                        .child(self.t("voice.dictate_stop"))
                        .on_click(
                            cx.listener(|this, _, w, cx| {
                                this.finish_dictation(false, false, w, cx)
                            }),
                        ),
                )
            })
    }

    pub(super) fn speech_bar(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let paused = self.voice.phase == VoicePhase::Paused;
        let label = self.t(if paused {
            "voice.resume"
        } else {
            "voice.pause"
        });
        row()
            .bg(p.layer)
            .text_size(px(13.))
            .w_full()
            .py(px(5.))
            .px(px(10.))
            .rounded(px(12.))
            .mb(px(8.))
            .gap(px(7.))
            .child(self.meter())
            .child(div().flex_1().truncate().child(self.t(if paused {
                "voice.pause"
            } else {
                "voice.state_speaking"
            })))
            .child(
                p.button("pause", label)
                    .child(icon(if paused { "play" } else { "pause" }, 15.))
                    .child(label)
                    .on_click(cx.listener(|this, _, _, _| {
                        this.engine.audio.toggle_speech_pause(&this.engine.host);
                    })),
            )
            .child(
                p.button("stop-playback", self.t("voice.stop_speaking"))
                    .child(icon("square", 14.))
                    .on_click(cx.listener(|this, _, _, _| {
                        this.engine.audio.stop_speech(&this.engine.host);
                    })),
            )
    }

    /// Switching views only resizes the surface. Audio and transcription tasks
    /// keep their existing session and the draft remains in the editor.
    pub(super) fn size_call(&mut self, w: &mut Window) {
        let compact = self.voice.mode == VoiceMode::Call
            && !self.speech.transcript
            && self.menu.is_none()
            && self.session.attachments.is_empty();
        if !compact {
            if let Some(previous) = self.speech.expanded.take() {
                w.resize(previous);
            }
        } else if self.speech.expanded.is_none() {
            let pad = gpui_kit::component::window_paddings(w);
            let current = w.viewport_size();
            self.speech.expanded = Some(if current.height < px(300.) {
                self.panel_size
            } else {
                current
            });
            w.resize(size(
                px(704.) + pad.left + pad.right,
                px(228.) + pad.top + pad.bottom,
            ));
        }
    }

    pub(super) fn toggle_transcript(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.speech.transcript = !self.speech.transcript;
        self.size_call(w);
        self.scroll.scroll_to_bottom();
        self.voice_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn call_view(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let muted = self.voice.muted;
        let state = self.t(match self.voice.phase {
            VoicePhase::Connecting => "voice.state_connecting",
            VoicePhase::Thinking => "voice.state_thinking",
            VoicePhase::ToolRunning => "voice.state_tool",
            VoicePhase::Speaking => "voice.state_speaking",
            VoicePhase::Transcribing => "voice.state_transcribing",
            VoicePhase::Muted => "voice.state_muted",
            _ if muted => "voice.state_muted",
            _ => "voice.state_listening",
        });
        let ptt = self.voice.input_mode == VoiceInputMode::PushToTalk;
        let caption = self.engine.voice.lock().unwrap().caption.clone();
        let label = self.t(if self.speech.transcript {
            "voice.call_compact"
        } else {
            "voice.call_transcript"
        });
        let mute = self.t(if muted {
            "voice.call_unmute"
        } else {
            "voice.call_mute"
        });
        let compact = w.viewport_size().width < px(610.);
        let status = self
            .voice
            .status
            .as_ref()
            .map(|s| s.render(self.settings.language))
            .unwrap_or_else(|| state.to_owned());
        let mut view = column()
            .w_full()
            .flex_1()
            .min_h_0()
            .items_center()
            .when(!self.session.attachments.is_empty(), |v| {
                v.child(self.attachments(cx))
            });
        if self.speech.transcript {
            if self.session.turns.is_empty() {
                view = view.child(
                    column()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .text_color(p.muted)
                        .child(self.t("voice.call_empty")),
                );
            } else {
                view = view.child(self.feed(cx));
            }
        }
        let identity = row()
            .min_w_0()
            .flex_1()
            .gap(px(12.))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .when(!compact, |v| {
                v.child(
                    row()
                        .h(px(56.))
                        .px(px(12.))
                        .bg(p.selected)
                        .rounded(px(18.))
                        .child(self.meter()),
                )
            })
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(if compact { 16. } else { 20. }))
                            .truncate()
                            .child(status),
                    )
                    .when_some(self.profile(), |v, profile| {
                        v.child(
                            div()
                                .truncate()
                                .text_color(p.muted)
                                .text_size(px(13.))
                                .child(if self.voice.call_engine == CallEngine::Live3 {
                                    format!("Live 3 · {}", profile.profile.model)
                                } else {
                                    profile.profile.model.clone()
                                }),
                        )
                    }),
            );
        let actions = row()
            .flex_wrap()
            .justify_center()
            .child(
                p.button("call-attach", self.t("app.attach"))
                    .child(icon("paperclip", 16.))
                    .on_click(cx.listener(|this, _, w, cx| this.pick_files(w, cx))),
            )
            .gap(px(10.))
            .child(
                p.button("mute", mute)
                    .px(px(10.))
                    .bg(if muted { p.selected } else { p.raised })
                    .child(icon(if muted { "mic-off" } else { "mic" }, 17.))
                    .when(!compact, |v| v.child(mute))
                    .on_click(cx.listener(|this, _, _, _| {
                        this.engine
                            .audio
                            .set_voice_mute(&this.engine.host, !this.voice.muted);
                    })),
            )
            .child(
                p.button("interrupt", self.t("voice.interrupt"))
                    .px(px(10.))
                    .bg(p.raised)
                    .child(icon("square", 15.))
                    .when(!compact, |b| b.child(self.t("voice.interrupt")))
                    .on_click(cx.listener(|this, _, _, _| {
                        this.engine.audio.interrupt_voice(&this.engine.host);
                    })),
            )
            .child(
                p.button("hangup", self.t("voice.call_end"))
                    .px(px(12.))
                    .bg(p.bad)
                    .text_color(p.ink)
                    .child(icon("phone-off", 17.))
                    .child(self.t("voice.call_hang_up"))
                    .on_click(cx.listener(|this, _, _, _| {
                        this.engine.audio.stop_voice_call(&this.engine.host);
                    })),
            );
        view.child(
            column()
                .w_full()
                .flex_shrink_0()
                .gap(px(10.))
                .items_center()
                .p(px(14.))
                .child(
                    row()
                        .w_full()
                        .h(px(58.))
                        .gap(px(8.))
                        .child(identity)
                        .child(actions),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(22.))
                        .text_size(px(13.))
                        .text_color(p.accent)
                        .truncate()
                        .child(if caption.is_empty() {
                            self.t(if muted {
                                "voice.call_muted_hint"
                            } else if ptt {
                                "voice.ptt_hint"
                            } else {
                                "voice.call_short_tip"
                            })
                            .to_owned()
                        } else {
                            caption
                        }),
                )
                .child(
                    row()
                        .w_full()
                        .border_t_1()
                        .border_color(p.border)
                        .pt(px(8.))
                        .gap(px(5.))
                        .flex_wrap()
                        .justify_between()
                        .when(self.notice.is_some(), |v| v.child(self.banner(cx)))
                        .when(ptt && !muted, |v| {
                            v.child(
                                p.button("hold", self.t("voice.call_ptt_hold"))
                                    .px(px(14.))
                                    .bg(if self.voice.ptt_active {
                                        p.primary
                                    } else {
                                        p.selected
                                    })
                                    .text_color(if self.voice.ptt_active {
                                        p.ink
                                    } else {
                                        p.accent
                                    })
                                    .child(icon("mic", 15.))
                                    .child(self.t(if self.voice.ptt_active {
                                        "voice.call_ptt_speaking"
                                    } else {
                                        "voice.call_ptt_hold"
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, _| {
                                            this.speech.pointer = true;
                                            this.engine.audio.voice_ptt_press(&this.engine.host);
                                        }),
                                    ),
                            )
                        })
                        .child(
                            row()
                                .gap(px(5.))
                                .justify_center()
                                .flex_wrap()
                                .children([(false, "voice.handsfree"), (true, "voice.ptt")].map(
                                    |(held, k)| {
                                        p.button(k, self.t(k))
                                            .px(px(9.))
                                            .when(held == ptt, |b| {
                                                b.bg(p.selected).text_color(p.accent)
                                            })
                                            .child(self.t(k))
                                            .on_click(cx.listener(move |this, _, _, _| {
                                                this.engine.audio.set_call_input_mode(
                                                    &this.engine.host,
                                                    if held {
                                                        VoiceInputMode::PushToTalk
                                                    } else {
                                                        VoiceInputMode::HandsFree
                                                    },
                                                );
                                            }))
                                    },
                                ))
                                .child(
                                    p.button("transcript", label)
                                        .px(px(9.))
                                        .child(icon("message-square", 15.))
                                        .when(!compact, |v| v.child(label))
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.toggle_transcript(w, cx)
                                        })),
                                ),
                        ),
                ),
        )
    }
}
