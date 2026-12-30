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

    /// The keys of a chord with the names printed on the keyboard.
    pub(super) fn key_names(&self, chord: &str) -> Vec<String> {
        // A trailing separator is the plus key itself.
        let (keys, plus) = match chord.strip_suffix("++") {
            Some(rest) => (rest, true),
            None => (chord, false),
        };
        keys.split('+')
            .map(|key| match key.to_ascii_lowercase().as_str() {
                "shift" => self.t("key.shift").into(),
                "space" => self.t("key.space").into(),
                "enter" => self.t("help.enter").into(),
                _ => key.to_owned(),
            })
            .chain(plus.then(|| "+".to_owned()))
            .collect()
    }

    /// A palette of actions, or the shortcuts grouped by what they are for.
    pub(super) fn help_view(&self, guide: &Guide, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let query = guide.filter.read(cx).value().trim().to_lowercase();
        let filter = self.t(if guide.actions {
            "help.actions"
        } else {
            "help.filter"
        });
        let view = column().w_full().min_h_0().child(
            row()
                .w_full()
                .flex_shrink_0()
                .h(px(48.))
                .pl(px(16.))
                .pr(px(8.))
                .gap(px(6.))
                .border_b_1()
                .border_color(p.border)
                .child(icon("search", 15.).text_color(p.muted))
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&guide.filter)
                            .appearance(false)
                            .aria_label(filter),
                    ),
                )
                .child(
                    p.button("help-close", self.t("key.close"))
                        .child(icon("x", 16.))
                        .on_click(cx.listener(|s, _, w, cx| s.toggle_help(w, cx))),
                ),
        );
        let list = column()
            .id("guide-list")
            .h(px(330.))
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&guide.scroll);
        let empty = || {
            div()
                .p(px(12.))
                .text_size(px(13.))
                .text_color(p.muted)
                .child(self.t("help.empty"))
        };
        if guide.actions {
            let actions = self.quick_actions(&query);
            return view.child(
                list.p(px(6.))
                    .when(actions.is_empty(), |v| v.child(empty()))
                    .children(actions.into_iter().enumerate().map(|(i, (label, action))| {
                        let glyph = match action {
                            QuickAction::Clipboard(true) => "image",
                            QuickAction::Clipboard(false) => "clipboard-type",
                            QuickAction::Skill(_) => "book-open",
                            QuickAction::Command(slug) => self
                                .commands
                                .iter()
                                .find(|c| c.slug == slug)
                                .map_or("hash", menus::glyph),
                            QuickAction::File => "paperclip",
                        };
                        p.control(("quick-action", i), label.clone())
                            .w_full()
                            .h(px(34.))
                            .px(px(10.))
                            .gap(px(10.))
                            .justify_start()
                            .font_weight(FontWeight::NORMAL)
                            .text_size(px(14.))
                            .when(i == guide.selected, |b| b.bg(p.raised).text_color(p.text))
                            .child(icon(glyph, 15.))
                            .child(div().flex_1().min_w_0().truncate().child(label))
                            .on_click(cx.listener(move |s, _, w, cx| s.run_action(i, w, cx)))
                    })),
            );
        }
        let primary = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        let dictation = shortcut_name(
            self.settings.audio.dictation_shortcut,
            self.settings.language,
        );
        let groups = [
            (
                "help.group_window",
                vec![
                    ("help.open", self.settings.shortcut.clone()),
                    ("help.hide", "Esc".into()),
                    ("app.new_chat", format!("{primary}+N")),
                    ("app.open_full_app", format!("{primary}+J")),
                    ("app.settings", format!("{primary}+,")),
                    ("help.zoom_in", format!("{primary}++")),
                    ("help.zoom_out", format!("{primary}+-")),
                    ("help.zoom_reset", format!("{primary}+0")),
                    ("help.title", "F1".into()),
                    ("native.quit", format!("{primary}+Q")),
                ],
            ),
            (
                "help.group_write",
                vec![
                    ("app.send", "Enter".into()),
                    ("help.new_line", "Shift+Enter".into()),
                    ("tab.commands", "#".into()),
                    ("tab.skills", "/".into()),
                    ("help.context", "@".into()),
                    ("help.options", "Alt+↓".into()),
                    ("app.choose_file", format!("{primary}+O")),
                ],
            ),
            (
                "help.group_read",
                vec![
                    ("help.read", "F6".into()),
                    ("help.copy", format!("{primary}+Shift+C")),
                    ("app.stop", format!("{primary}+.")),
                ],
            ),
            (
                "help.group_voice",
                vec![
                    ("voice.dictate", dictation.into()),
                    ("help.call", format!("{primary}+Shift+L")),
                    ("general.call_shortcut", self.settings.call_shortcut.clone()),
                    ("help.mute", format!("{primary}+Shift+M")),
                    ("voice.call_transcript", format!("{primary}+J")),
                ],
            ),
        ];
        let mut found = false;
        let mut sections = Vec::new();
        for (title, entries) in groups {
            let rows = entries
                .into_iter()
                .filter(|(_, key)| !key.is_empty())
                .map(|(text, key)| (self.t(text), self.key_names(&key)))
                .filter(|(text, keys)| {
                    format!("{} {text} {}", self.t(title), keys.join("+"))
                        .to_lowercase()
                        .contains(&query)
                })
                .map(|(text, keys)| {
                    row()
                        .w_full()
                        .flex_shrink_0()
                        .min_h(px(32.))
                        .gap(px(12.))
                        .child(div().flex_1().min_w_0().child(text))
                        .child(
                            row()
                                .gap(px(4.))
                                .children(keys.into_iter().map(|k| p.key(k))),
                        )
                })
                .collect::<Vec<_>>();
            if rows.is_empty() {
                continue;
            }
            sections.push(
                column()
                    .w_full()
                    .flex_shrink_0()
                    .when(found, |d| d.mt(px(14.)))
                    .child(
                        div()
                            .pb(px(4.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.muted)
                            .child(self.t(title)),
                    )
                    .children(rows),
            );
            found = true;
        }
        view.child(
            list.py(px(12.))
                .px(px(16.))
                .text_size(px(13.))
                .when(!found, |v| v.child(empty()))
                .children(sections),
        )
    }
}
