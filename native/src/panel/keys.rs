use super::*;
use gpui_kit::component::input::Input;
use velt_core::audio::DictationShortcut as Shortcut;

pub(super) struct Guide {
    filter: Entity<InputState>,
    actions: bool,
    scroll: ScrollHandle,
    selected: usize,
}

enum QuickAction {
    Clipboard(bool),
    Skill(String),
    Command(String),
    File,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Capture {
    Global(&'static str),
    Dictation(Shortcut),
}

pub(super) fn shortcut_matches(binding: Shortcut, key: &Keystroke) -> bool {
    let m = key.modifiers;
    let primary = if cfg!(target_os = "macos") {
        m.platform
    } else {
        m.control
    };
    match binding {
        Shortcut::PrimaryShiftV => primary && m.shift && !m.alt && key.key == "v",
        Shortcut::PrimaryShiftSpace => primary && m.shift && !m.alt && key.key == "space",
        Shortcut::CtrlSpace => m.control && !m.shift && !m.alt && !m.platform && key.key == "space",
        Shortcut::AltSpace => m.alt && !m.control && !m.shift && !m.platform && key.key == "space",
        Shortcut::F8 => !m.modified() && key.key == "f8",
        Shortcut::RightCtrl | Shortcut::Disabled => false,
    }
}

pub(super) fn shortcut_name(binding: Shortcut, language: Language) -> &'static str {
    match binding {
        Shortcut::PrimaryShiftV if cfg!(target_os = "macos") => "Cmd+Shift+V",
        Shortcut::PrimaryShiftV => "Ctrl+Shift+V",
        Shortcut::PrimaryShiftSpace if cfg!(target_os = "macos") => "Cmd+Shift+Space",
        Shortcut::PrimaryShiftSpace => "Ctrl+Shift+Space",
        Shortcut::CtrlSpace => "Ctrl+Space",
        Shortcut::AltSpace => "Alt+Space",
        Shortcut::RightCtrl => language.text("voice.shortcut_right_ctrl_short"),
        Shortcut::F8 => "F8",
        Shortcut::Disabled => language.text("voice.shortcut_off"),
    }
}

fn chord(k: &Keystroke) -> Option<String> {
    let mut parts = Vec::new();
    let m = k.modifiers;
    if m.control {
        parts.push("Ctrl");
    }
    if m.alt {
        parts.push("Alt");
    }
    if m.shift {
        parts.push("Shift");
    }
    if m.platform {
        parts.push("Super");
    }
    if parts.is_empty() {
        return None;
    }
    let key = match k.key.as_str() {
        "space" => "Space",
        "enter" => "Enter",
        "," => "Comma",
        "." => "Period",
        "-" => "Minus",
        "=" => "Equal",
        "/" => "Slash",
        ";" => "Semicolon",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        other => other,
    }
    .to_ascii_uppercase();
    parts.push(&key);
    let name = parts.join("+");
    name.parse::<global_hotkey::hotkey::HotKey>()
        .ok()
        .map(|_| name)
}

impl Panel {
    pub(super) fn begin_capture(
        &mut self,
        capture: Capture,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.capture == Some(capture) {
            self.capture = None;
            self.notice = None;
        } else {
            self.feed_focus.focus(w, cx);
            self.capture = Some(capture);
            self.notice = Some(match capture {
                Capture::Global(_) => self.t("general.shortcut_listening").into(),
                Capture::Dictation(s) => self
                    .t("voice.shortcut_wait")
                    .replace("{shortcut}", shortcut_name(s, self.settings.language))
                    .into(),
            });
        }
        cx.notify();
    }

    pub(super) fn capture_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(capture) = self.capture else {
            return false;
        };
        if k.key == "escape" {
            self.capture = None;
            self.notice = None;
        } else {
            match capture {
                Capture::Global(field) => {
                    if let Some(combo) = chord(k) {
                        if let Some(form) = self.form.as_mut() {
                            form.set(field, &combo, w, cx);
                        }
                        self.capture = None;
                        self.notice = None;
                    } else {
                        self.notice = Some(self.t("general.shortcut_need_modifier").into());
                    }
                }
                Capture::Dictation(binding) if shortcut_matches(binding, k) => {
                    self.shortcut_detected()
                }
                _ => {}
            }
        }
        true
    }

    pub(super) fn shortcut_detected(&mut self) {
        self.notice = Some(self.t("voice.shortcut_ok").into());
        self.capture = None;
    }

    pub(super) fn toggle_help(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.help.take().is_some() {
            if self.menu.is_none() {
                self.focus(w, cx);
            } else {
                self.feed_focus.focus(w, cx);
            }
        } else {
            self.open_guide(false, w, cx);
        }
        cx.notify();
    }

    pub(super) fn open_actions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_guide(true, w, cx);
    }

    fn open_guide(&mut self, actions: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.expand(w, cx);
        let label = self.t(if actions {
            "help.actions"
        } else {
            "help.filter"
        });
        let filter = cx.new(|cx| InputState::new(w, cx).placeholder(label));
        cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(guide) = &mut this.help
            {
                guide.selected = 0;
                guide.scroll.scroll_to_item(0);
                cx.notify();
            }
        })
        .detach();
        filter.update(cx, |i, cx| i.focus(w, cx));
        self.help = Some(Guide {
            filter,
            actions,
            scroll: ScrollHandle::new(),
            selected: 0,
        });
        cx.notify();
    }

    fn quick_actions(&self, query: &str) -> Vec<(String, QuickAction)> {
        let mut choices = Vec::new();
        if self.clipboard.image || self.clipboard.unknown {
            choices.push((
                self.t("app.suggest_screenshot").into(),
                QuickAction::Clipboard(true),
            ));
        }
        if self.clipboard.text || self.clipboard.unknown {
            choices.push((
                self.t("app.suggest_clipboard").into(),
                QuickAction::Clipboard(false),
            ));
        }
        let editors = self.engine.editors.borrow();
        if let Some(name) = editors.recent_skill.as_ref()
            && self
                .skills
                .iter()
                .any(|skill| skill.enabled && &skill.name == name)
        {
            choices.push((format!("/{name}"), QuickAction::Skill(name.clone())));
        }
        for cmd in self.commands.iter().filter(|cmd| cmd.enabled) {
            choices.push((
                format!(
                    "{} · #{}",
                    menus::command_label(cmd, self.settings.language),
                    cmd.slug
                ),
                QuickAction::Command(cmd.slug.clone()),
            ));
        }
        choices.push((self.t("app.choose_file").into(), QuickAction::File));
        choices.retain(|(label, _)| label.to_lowercase().contains(query));
        choices
    }

    fn run_action(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(guide) = &self.help else { return };
        let query = guide.filter.read(cx).value().trim().to_lowercase();
        let Some((label, action)) = self.quick_actions(&query).into_iter().nth(index) else {
            return;
        };
        self.toggle_help(w, cx);
        match action {
            QuickAction::Clipboard(image) => {
                if self.text(cx).trim().is_empty() {
                    self.set_text(label, w, cx);
                }
                self.attach_clipboard(image, w, cx);
            }
            QuickAction::Skill(name) => {
                self.skill = Some(name);
                self.references.clear();
            }
            QuickAction::Command(slug) => self.command(&slug, w, cx),
            QuickAction::File => self.pick_files(w, cx),
        }
    }

    pub(super) fn guide_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(guide) = &self.help else {
            return false;
        };
        if !guide.actions {
            return false;
        }
        let query = guide.filter.read(cx).value().trim().to_lowercase();
        let n = self.quick_actions(&query).len().max(1);
        let index = match key.key.as_str() {
            "enter" => {
                self.run_action(guide.selected, w, cx);
                return true;
            }
            "down" => (guide.selected + 1) % n,
            "up" => (guide.selected + n - 1) % n,
            _ => return false,
        };
        guide.scroll.scroll_to_item(index);
        self.help.as_mut().unwrap().selected = index;
        true
    }

    pub(super) fn help_view(&self, guide: &Guide, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let query = guide.filter.read(cx).value().trim().to_lowercase();
        let view = column()
            .size_full()
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(18.))
                            .child(self.t(if guide.actions {
                                "cmd.more_actions"
                            } else {
                                "help.title"
                            })),
                    )
                    .child(
                        p.button("help-close", self.t("key.close"))
                            .child(icon("x", 16.))
                            .on_click(cx.listener(|s, _, w, cx| s.toggle_help(w, cx))),
                    ),
            )
            .child(
                Input::new(&guide.filter).aria_label(self.t(if guide.actions {
                    "help.actions"
                } else {
                    "help.filter"
                })),
            );
        let list = column()
            .id("guide-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&guide.scroll)
            .gap(px(6.));
        if guide.actions {
            let actions = self.quick_actions(&query);
            return view.child(
                list.when(actions.is_empty(), |v| v.child(self.t("help.empty")))
                    .children(actions.into_iter().enumerate().map(|(i, (label, _))| {
                        p.button(("quick-action", i), label.clone())
                            .px(px(10.))
                            .justify_start()
                            .when(i == guide.selected, |b| {
                                b.bg(p.selected).text_color(p.accent)
                            })
                            .child(div().truncate().child(label))
                            .on_click(cx.listener(move |s, _, w, cx| s.run_action(i, w, cx)))
                    })),
            );
        }
        let primary = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        let guide = [
            ("help.open", self.settings.shortcut.clone()),
            ("general.call_shortcut", self.settings.call_shortcut.clone()),
            ("app.settings", format!("{primary}+,")),
            ("app.new_chat", format!("{primary}+N")),
            ("app.open_full_app", format!("{primary}+J")),
            ("app.choose_file", format!("{primary}+O")),
            ("help.context", "@".into()),
            ("help.options", "Alt+↓".into()),
            ("help.new_line", "Shift+Enter".into()),
            ("app.send", "Enter".into()),
            ("help.read", "F6".into()),
            ("help.copy", format!("{primary}+Shift+C")),
            ("help.hide", "Esc".into()),
            ("app.stop", format!("{primary}+.")),
            ("help.call", format!("{primary}+Shift+L")),
            ("help.mute", format!("{primary}+Shift+M")),
            ("voice.call_transcript", format!("{primary}+J")),
            (
                "voice.dictate",
                shortcut_name(
                    self.settings.audio.dictation_shortcut,
                    self.settings.language,
                )
                .into(),
            ),
            ("help.zoom_in", format!("{primary}++")),
            ("help.zoom_out", format!("{primary}+-")),
            ("help.zoom_reset", format!("{primary}+0")),
            ("tab.commands", "#".into()),
            ("tab.skills", "/".into()),
            ("help.title", "F1".into()),
            ("native.quit", format!("{primary}+Q")),
        ];
        let entries: Vec<_> = guide
            .into_iter()
            .map(|(text, key)| (text, key.replace("Shift", self.t("key.shift"))))
            .filter(|(text, key)| {
                !key.is_empty()
                    && format!("{} {key}", self.t(text))
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        view.child(
            list.when(entries.is_empty(), |v| v.child(self.t("help.empty")))
                .children(entries.into_iter().map(|(name, key)| {
                    row()
                        .flex_shrink_0()
                        .gap(px(12.))
                        .child(div().flex_1().child(self.t(name)))
                        .child(
                            div()
                                .bg(p.raised)
                                .rounded(px(7.))
                                .p(px(6.))
                                .text_size(px(13.))
                                .child(key),
                        )
                })),
        )
    }
}
