mod audio;
mod connections;
mod general;
mod library;
mod navigation;
pub(super) use navigation::Destination;
mod skill_editor;

use super::*;
use gpui_kit::component::input::Input;
use std::{collections::HashMap, sync::atomic::Ordering};
use velt_core::{
    audio::{AudioDevices, AudioSettings, VoiceCatalogPage},
    commands::SaveCommandInput,
    config::{Profile, SearchProvider, Secret},
    provider::CatalogModel,
    update::UpdateStatus,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tab {
    Connections,
    Commands,
    Skills,
    Tools,
    Voice,
    General,
    Updates,
}
impl Tab {
    fn label(self) -> &'static str {
        match self {
            Self::Connections => "tab.connections",
            Self::Commands => "tab.commands",
            Self::Skills => "tab.skills",
            Self::Tools => "tab.tools",
            Self::Voice => "tab.voice",
            Self::General => "tab.general",
            Self::Updates => "update.section",
        }
    }
}

pub(super) struct Form {
    original: Option<navigation::Checkpoint>,
    tab: Tab,
    scroll: ScrollHandle,
    fields: HashMap<&'static str, Entity<InputState>>,
    editing: Profile,
    /// Connections open as a list. An editor replaces it for one profile.
    list: bool,
    /// The library row that shows its secondary actions.
    open: Option<String>,
    session_only: bool,
    key_source: Option<String>,
    advanced: bool,
    clear: bool,
    confirm: Option<String>,
    audio: AudioSettings,
    devices: AudioDevices,
    audio_page: audio::AudioPage,
    catalog: Option<VoiceCatalogPage>,
    models: Vec<CatalogModel>,
    search: SearchProvider,
    mine: bool,
    licensed: bool,
    command: Option<SaveCommandInput>,
    skill: Option<(String, Option<String>)>,
    skill_extra: Option<Vec<String>>,
    body: Option<Entity<TextareaState>>,
}

impl Form {
    pub(super) fn set(
        &mut self,
        id: &'static str,
        value: &str,
        w: &mut Window,
        cx: &mut Context<Panel>,
    ) {
        let value = value.to_owned();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(value)
                .masked(id == "key")
        });
        // Filters and the save bar follow the text while it is typed.
        cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        self.fields.insert(id, input);
    }
    /// Placeholder text. It never replaces the label above the field.
    fn hint(&self, id: &str, text: &'static str, w: &mut Window, cx: &mut Context<Panel>) {
        self.fields[id].update(cx, |field, cx| field.set_placeholder(text, w, cx));
    }
    fn value(&self, id: &str, cx: &App) -> String {
        self.fields[id].read(cx).value().trim().to_owned()
    }
    fn secret(&self, cx: &App) -> Option<Secret> {
        let value = Secret::new(self.value("key", cx));
        (!value.is_empty()).then_some(value)
    }
    fn new(tab: Tab, panel: &Panel, w: &mut Window, cx: &mut Context<Panel>) -> Self {
        let profile = panel
            .profile()
            .map(|p| p.profile.clone())
            .unwrap_or_else(connections::blank);
        let mut form = Self {
            original: None,
            tab,
            scroll: ScrollHandle::new(),
            fields: HashMap::new(),
            editing: profile,
            list: false,
            open: None,
            session_only: false,
            key_source: None,
            advanced: false,
            clear: false,
            audio_page: Default::default(),
            confirm: None,
            audio: panel.settings.audio.clone(),
            devices: Default::default(),
            catalog: None,
            models: vec![],
            search: SearchProvider::Brave,
            mine: false,
            licensed: false,
            command: None,
            skill: None,
            skill_extra: None,
            body: None,
        };
        form.set("key", "", w, cx);
        match tab {
            Tab::Connections => {
                form.load_profile(form.editing.clone(), w, cx);
                form.list = !panel.settings.profiles.is_empty();
            }
            Tab::Voice => {
                form.set("voice", &form.audio.voice_id.clone(), w, cx);
                form.set("query", "", w, cx);
                form.set(
                    "language",
                    form.audio.stt_language.clone().as_deref().unwrap_or(""),
                    w,
                    cx,
                );
            }
            Tab::General => {
                form.set("quick", &panel.settings.shortcut, w, cx);
                form.set("call", &panel.settings.call_shortcut, w, cx);
            }
            Tab::Commands | Tab::Skills => {
                form.set("filter", "", w, cx);
                form.hint(
                    "filter",
                    panel.t(if tab == Tab::Commands {
                        "cmd.filter_placeholder"
                    } else {
                        "app.find_skill"
                    }),
                    w,
                    cx,
                );
            }
            Tab::Tools => form.search = form.editing.tools.search_provider.unwrap_or_default(),
            _ => {}
        }
        form.checkpoint(cx);
        form
    }
}

impl Panel {
    fn form(&self) -> &Form {
        self.form.as_ref().expect("settings open")
    }
    fn edit(&mut self) -> &mut Form {
        self.form.as_mut().expect("settings open")
    }

    pub(super) fn settings_tab(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        if self.voice.mode == VoiceMode::Dictation || self.speech.capturing() {
            return;
        }
        self.engine.audio.stop_mic_test(&self.engine.host);
        if self.voice.mode == VoiceMode::ReadAloud && self.voice.turn_id.is_none() {
            self.engine.audio.stop_speech(&self.engine.host);
        }
        self.expand(w, cx);
        self.menu = Some(Menu::Settings);
        self.capture = None;
        self.size_call(w);
        self.reading = false;
        self.notice = None;
        self.settings = self.engine.assistant.config.view();
        let form = Form::new(tab, self, w, cx);
        self.feed_focus.focus(w, cx);
        if let Some(field) = match tab {
            Tab::Connections if !form.list => Some("key"),
            Tab::Voice if self.settings.fish_audio_key_state == "missing" => Some("key"),
            _ => None,
        } {
            form.fields[field].update(cx, |state, cx| state.focus(w, cx));
        }
        self.form = Some(form);

        cx.notify();
    }

    fn field(&self, id: &'static str, label: &'static str) -> Div {
        column()
            .w_full()
            .flex_shrink_0()
            .gap(px(6.))
            .child(self.label(label))
            .child(self.input(id, label))
    }

    fn input(&self, id: &'static str, label: &'static str) -> Div {
        let field = &self.form().fields[id];
        let state = field.clone();
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .child(
                Styled::h(Input::new(field).aria_label(self.t(label)), px(34.))
                    .bg(self.palette.layer)
                    .text_size(px(14.)),
            )
            .child(probe(move |window, cx| {
                state.read(cx).focus_handle(cx).is_focused(window)
            }))
    }

    fn label(&self, key: &'static str) -> Div {
        div()
            .flex_shrink_0()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .child(self.t(key))
    }

    fn hint(&self, text: impl Into<SharedString>) -> Div {
        div()
            .text_size(px(13.))
            .line_height(relative(1.45))
            .text_color(self.palette.muted)
            .flex_shrink_0()
            .child(text.into())
    }

    /// A titled group. An empty title leaves only the frame.
    fn section(&self, title: &'static str, rows: Vec<AnyElement>) -> Div {
        column()
            .w_full()
            .flex_shrink_0()
            .gap(px(6.))
            .when(!title.is_empty(), |d| {
                d.child(self.label(title).text_color(self.palette.muted))
            })
            .child(self.palette.group(rows))
    }

    fn caption(&self, title: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
        let detail = detail.into();
        column()
            .flex_1()
            .min_w_0()
            .child(div().text_color(self.palette.text).child(title.into()))
            .when(!detail.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(self.palette.muted)
                        .child(detail),
                )
            })
    }

    /// A row with one control. The control moves below when it doesn't fit.
    fn entry(
        &self,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        control: impl IntoElement,
    ) -> AnyElement {
        row()
            .w_full()
            .min_h(px(42.))
            .px(px(10.))
            .py(px(5.))
            .gap(px(10.))
            .flex_wrap()
            .child(self.caption(title, detail).min_w(px(150.)))
            .child(control)
            .into_any_element()
    }

    /// The whole row is the target. The switch only shows the state.
    fn toggle(
        &self,
        key: &'static str,
        detail: impl Into<SharedString>,
        on: bool,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        self.palette
            .control(key, self.t(key))
            .role(Role::Switch)
            .aria_toggled(on.into())
            .w_full()
            .h_auto()
            .min_h(px(42.))
            .px(px(10.))
            .py(px(5.))
            .gap(px(14.))
            .justify_start()
            .text_size(px(14.))
            .font_weight(FontWeight::NORMAL)
            .child(self.caption(self.t(key), detail))
            .child(self.palette.switch(on))
            .on_click(cx.listener(move |this, _, w, cx| {
                change(this, w, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// One choice of a list too long, or too wordy, for a segmented control.
    fn option(
        &self,
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        selected: bool,
        cx: &mut Context<Self>,
        select: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let title = title.into();
        self.palette
            .control(id, title.clone())
            .role(Role::RadioButton)
            .aria_toggled(selected.into())
            .w_full()
            .h_auto()
            .min_h(px(36.))
            .px(px(10.))
            .py(px(5.))
            .gap(px(14.))
            .justify_start()
            .text_size(px(14.))
            .font_weight(FontWeight::NORMAL)
            .child(self.caption(title, detail))
            .child(
                div()
                    .size(px(16.))
                    .flex_shrink_0()
                    .text_color(self.palette.accent)
                    .when(selected, |d| d.child(icon("check", 16.))),
            )
            .on_click(cx.listener(move |this, _, w, cx| {
                select(this, w, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// A few short options, all visible at once.
    fn segments<T: Clone + PartialEq + 'static>(
        &self,
        id: &'static str,
        current: &T,
        values: impl IntoIterator<Item = (T, &'static str)>,
        cx: &mut Context<Self>,
        select: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let p = self.palette;
        row()
            .flex_wrap()
            .flex_shrink_0()
            .max_w_full()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(9.))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .children(values.into_iter().enumerate().map(|(i, (value, label))| {
                let on = &value == current;
                let select = select.clone();
                p.labelled((id, i), self.t(label))
                    .role(Role::RadioButton)
                    .aria_toggled(on.into())
                    .h(px(28.))
                    .rounded(px(7.))
                    // The outline keeps the selection visible at 3:1.
                    .border_1()
                    .border_color(if on { p.control } else { p.surface })
                    .when(on, |b| b.bg(p.raised).text_color(p.text))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        select(this, value.clone(), w, cx);
                        cx.notify();
                    }))
            }))
    }

    fn secondary(&self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
        self.palette
            .labelled(id, label)
            .px(px(12.))
            .bg(self.palette.raised)
            .text_color(self.palette.text)
            .when(self.pending, |b| b.opacity(0.6).cursor_default())
    }

    fn primary(&self, id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
        self.palette
            .primary(id, label)
            .when(self.pending, |b| b.opacity(0.6).cursor_default())
    }

    /// The second press confirms, so the armed button stands out.
    fn danger(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        confirmation: &str,
    ) -> Stateful<Div> {
        let p = self.palette;
        if self.form().confirm.as_deref() == Some(confirmation) {
            let label = label.into();
            p.filled(id, label.clone(), p.bad).child(label)
        } else {
            p.labelled(id, label).text_color(p.bad)
        }
    }

    fn status_key(&self, state: &str) -> &'static str {
        self.t(match state {
            "session" => "connection.key_session",
            "saved" => "connection.key_saved",
            _ => "connection.key_missing",
        })
    }

    fn session_option(&self, cx: &mut Context<Self>) -> AnyElement {
        self.toggle(
            "connection.key_session_option",
            "",
            self.form().session_only,
            cx,
            |this, _, _| {
                this.edit().session_only = !this.form().session_only;
            },
        )
    }

    fn confirm(&mut self, key: &'static str, cx: &mut Context<Self>) -> bool {
        if self.form().confirm.as_deref() == Some(key) {
            self.edit().confirm = None;
            self.notice = None;
            return true;
        }
        let prompt = self
            .t(key)
            .replace("{provider}", self.form().search.name())
            .replace("{name}", &self.form().editing.name);
        self.edit().confirm = Some(key.into());
        self.notice = Some(
            format!(
                "{} {}",
                prompt,
                self.localized(
                    "Press the same button again to confirm.",
                    "Vuelve a pulsar el mismo botón para confirmar."
                )
            )
            .into(),
        );
        cx.notify();
        false
    }

    fn saved(
        &mut self,
        result: velt_core::Result<SettingsView>,
        key: &'static str,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(settings) => {
                self.settings = settings;
                self.notice = Some(self.t(key).into());
                self.engine.refresh_tray();
            }
            Err(e) => self.notice = Some(Notice::error(&e.0, self.settings.language)),
        }
        cx.notify();
    }

    /// Ignore stale responses after closing or switching tabs. A form entity is
    /// unique to that tab, even if the same tab has since been opened again.
    fn complete<T: Send + 'static>(
        &mut self,
        task: tokio::task::JoinHandle<velt_core::Result<T>>,
        w: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.pending = true;
        let id = self.form().fields["key"].entity_id();
        self.notice = None;
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|_| Err(velt_core::Error::message("error.worker")));
            let _ = this.update_in(cx, |this, w, cx| {
                this.pending = false;
                this.settings = this.engine.assistant.config.view();
                if this
                    .form
                    .as_ref()
                    .is_some_and(|f| f.fields["key"].entity_id() == id)
                {
                    match result {
                        Ok(value) => done(this, value, w, cx),
                        Err(e) => this.notice = Some(Notice::error(&e.0, this.settings.language)),
                    }
                }
                this.engine.refresh_tray();
                cx.notify();
            });
        })
        .detach();
    }

    fn sidebar(&self, tight: bool, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let current = self.form().tab;
        let item = |id: &'static str, glyph, label: &'static str| {
            if tight {
                p.button(id, label).w_full().child(icon(glyph, 16.))
            } else {
                p.control(id, label)
                    .w_full()
                    .px(px(10.))
                    .gap(px(10.))
                    .justify_start()
                    .child(icon(glyph, 16.))
                    .child(div().flex_1().min_w_0().truncate().child(label))
            }
        };
        column()
            .h_full()
            .flex_shrink_0()
            .w(px(if tight { 52. } else { 176. }))
            .p(px(8.))
            .gap(px(2.))
            .border_r_1()
            .border_color(p.border)
            .child(
                row()
                    .h(px(36.))
                    .w_full()
                    .flex_shrink_0()
                    .px(px(10.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                    .when(!tight, |d| d.child(self.t("app.settings"))),
            )
            .children(
                [
                    (Tab::Connections, "plug"),
                    (Tab::Commands, "hash"),
                    (Tab::Skills, "book-open"),
                    (Tab::Tools, "globe"),
                    (Tab::Voice, "audio-lines"),
                    (Tab::General, "sliders-horizontal"),
                    (Tab::Updates, "download"),
                ]
                .map(|(tab, glyph)| {
                    item(tab.label(), glyph, self.t(tab.label()))
                        .role(Role::Tab)
                        .aria_selected(tab == current)
                        .when(tab == current, |b| b.bg(p.raised).text_color(p.text))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if this.form().tab != tab {
                                this.navigate(Destination::Tab(tab), w, cx)
                            }
                        }))
                }),
            )
            .child(div().flex_1())
            .child(
                item("quit", "power", self.t("native.quit")).on_click(
                    cx.listener(|this, _, w, cx| this.navigate(Destination::Quit, w, cx)),
                ),
            )
    }

    /// The name of the item being edited, or of the current section.
    fn screen(&self) -> (String, bool) {
        let form = self.form();
        if let Some(command) = &form.command {
            let title = if command.id.is_some() {
                self.t("cmd.edit_named").replace("{slug}", &command.slug)
            } else {
                self.t("cmd.new").into()
            };
            return (title, true);
        }
        if let Some((name, _)) = &form.skill {
            let title = if name.is_empty() {
                self.t("skill.new").into()
            } else {
                self.t("skill.edit_named").replace("{name}", name)
            };
            return (title, true);
        }
        if form.tab == Tab::Connections && !form.list {
            let title = if form.editing.id.is_empty() {
                self.t("connection.new").into()
            } else {
                form.editing.name.clone()
            };
            return (title, true);
        }
        (self.t(form.tab.label()).into(), false)
    }

    /// Saving appears with the first change. Editors always show it.
    fn save_bar(&self, editor: bool, cx: &mut Context<Self>) -> Option<Div> {
        let form = self.form();
        let changed = form.changed(cx);
        if !editor && !changed {
            return None;
        }
        let bar = row()
            .flex_shrink_0()
            .w_full()
            .px(px(16.))
            .py(px(10.))
            .gap(px(8.))
            .border_t_1()
            .border_color(self.palette.border);
        let connection = form.tab == Tab::Connections;
        let bar = if connection && !form.editing.id.is_empty() {
            bar.child(
                self.danger(
                    "delete-profile",
                    self.t("connection.remove"),
                    "connection.remove_title",
                )
                .on_click(cx.listener(|this, _, w, cx| this.delete_profile(w, cx))),
            )
            .child(div().flex_1())
        } else {
            bar.child(
                self.hint(if changed { self.t("app.unsaved") } else { "" })
                    .flex_1(),
            )
        };
        Some(
            bar.when(connection, |d| {
                d.child(
                    self.secondary("test", self.t("connection.test"))
                        .on_click(cx.listener(|this, _, w, cx| this.test_profile(false, w, cx))),
                )
            })
            .child(
                self.primary("save", self.t("app.save"))
                    .on_click(cx.listener(|this, _, w, cx| match this.form().tab {
                        Tab::Connections => this.save_profile(None, w, cx),
                        Tab::Commands | Tab::Skills => this.save_entry(None, w, cx),
                        Tab::Tools => this.save_tools(None, w, cx),
                        Tab::Voice => this.save_audio(None, w, cx),
                        Tab::General => this.save_bindings(None, w, cx),
                        Tab::Updates => {}
                    })),
            ),
        )
    }

    pub(super) fn settings_view(&self, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let form = self.form();
        let (title, editor) = self.screen();
        let back = editor && !(form.tab == Tab::Connections && self.settings.profiles.is_empty());
        let actions = (!editor).then(|| self.library_actions(cx));
        let body = match form.tab {
            Tab::Connections if form.list => self.connection_list(cx),
            Tab::Connections => self.connection_editor(cx),
            Tab::General => self.general(cx),
            Tab::Voice => self.audio_preferences(cx),
            Tab::Tools => self.tools(cx),
            Tab::Updates => self.update_preferences(cx),
            Tab::Commands => self.commands_screen(cx),
            Tab::Skills => self.skills_screen(cx),
        };
        let tight = w.viewport_size().width < px(620.);
        row()
            .id("settings-view")
            .track_focus(&self.feed_focus)
            .size_full()
            .items_stretch()
            .text_size(px(14.))
            .child(self.sidebar(tight, cx))
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        row()
                            .w_full()
                            .h(px(52.))
                            .flex_shrink_0()
                            .pl(px(if back { 10. } else { 20. }))
                            .pr(px(10.))
                            .gap(px(6.))
                            .when(back, |d| {
                                d.child(
                                    p.button("back", self.t("cmd.back"))
                                        .child(icon("chevron-left", 18.))
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.navigate(Destination::Tab(this.form().tab), w, cx)
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(16.))
                                    .on_mouse_down(MouseButton::Left, |_, w, _| {
                                        w.start_window_move()
                                    })
                                    .child(title),
                            )
                            .when(self.pending, |v| {
                                v.child(self.hint(self.t("voice.loading")))
                            })
                            .children(actions)
                            .child(
                                p.button("close-settings", self.t("app.close"))
                                    .child(icon("x", 16.))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.navigate(Destination::Panel, w, cx)
                                    })),
                            ),
                    )
                    .when(form.tab == Tab::Voice, |d| {
                        d.child(self.audio_pages(cx).px(px(20.)).pt(px(2.)).pb(px(12.)))
                    })
                    .child(
                        column()
                            .id(form.tab.label())
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .track_scroll(&form.scroll)
                            .overflow_y_scroll()
                            .px(px(20.))
                            .pt(px(4.))
                            .pb(px(24.))
                            .child(
                                reveal_focus(div().w_full(), &form.scroll, &self.revealed)
                                    .child(body.max_w(px(640.))),
                            ),
                    )
                    .when(self.notice.is_some(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .flex_shrink_0()
                                .px(px(16.))
                                .child(self.banner(cx)),
                        )
                    })
                    .children(self.save_bar(editor, cx)),
            )
    }
}

/// Sections, or the fields of an editor.
fn stack() -> Div {
    column().flex_shrink_0().w_full().gap(px(16.))
}
fn line() -> Div {
    row().w_full().flex_shrink_0().gap(px(8.)).flex_wrap()
}
