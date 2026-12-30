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
        if matches!(id, "filter" | "model-filter" | "workspace") {
            cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
        }
        self.fields.insert(id, input);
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
            Tab::Connections => form.load_profile(form.editing.clone(), w, cx),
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
            Tab::Commands | Tab::Skills => form.set("filter", "", w, cx),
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
            Tab::Connections => Some(if self.settings.profiles.is_empty() {
                "model"
            } else {
                "key"
            }),
            Tab::Voice if self.settings.fish_audio_key_state == "missing" => Some("key"),
            Tab::Tools => Some("key"),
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
            .gap(px(5.))
            .text_size(px(13.))
            .child(self.t(label))
            .child(Input::new(&self.form().fields[id]).aria_label(self.t(label)))
    }

    fn heading(&self, key: &'static str) -> Div {
        div()
            .pt(px(9.))
            .w_full()
            .flex_shrink_0()
            .font_weight(FontWeight::SEMIBOLD)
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

    fn action(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
    ) -> Stateful<Div> {
        let label = label.into();
        self.palette
            .button(id, label.clone())
            .px(px(10.))
            .h(px(32.))
            .max_w_full()
            .rounded(px(10.))
            .when(selected, |b| {
                b.bg(self.palette.selected).text_color(self.palette.accent)
            })
            .when(!selected, |b| {
                b.bg(self.palette.raised).text_color(self.palette.text)
            })
            .child(div().truncate().child(label))
    }

    fn primary(&self, id: &'static str, key: &'static str) -> Stateful<Div> {
        self.action(id, self.t(key), false)
            .bg(self.palette.primary)
            .text_color(self.palette.ink)
            .when(self.pending, |b| b.opacity(0.55).cursor_default())
    }

    fn check(
        &self,
        key: &'static str,
        checked: bool,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.palette
            .button(key, self.t(key))
            .justify_start()
            .h_auto()
            .min_h(px(30.))
            .max_w_full()
            .px(px(4.))
            .text_color(self.palette.text)
            .child(
                icon(if checked { "square-check" } else { "square" }, 16.).text_color(if checked {
                    self.palette.accent
                } else {
                    self.palette.muted
                }),
            )
            .child(div().flex_1().child(self.t(key)))
            .on_click(cx.listener(move |this, _, w, cx| {
                change(this, w, cx);
                cx.notify();
            }))
    }

    fn choices<T: Copy + PartialEq + 'static>(
        &self,
        key: &'static str,
        current: T,
        values: &[(T, &'static str)],
        cx: &mut Context<Self>,
        select: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + Copy + 'static,
    ) -> Div {
        column()
            .w_full()
            .flex_shrink_0()
            .gap(px(6.))
            .text_size(px(13.))
            .child(self.t(key))
            .child(
                row()
                    .gap(px(5.))
                    .flex_wrap()
                    .children(values.iter().enumerate().map(|(i, &(value, label))| {
                        let combo = match label {
                            "voice.shortcut_primary_shift_space" => "Ctrl + Shift + Space",
                            "voice.shortcut_primary_shift_v" => "Ctrl + Shift + V",
                            "voice.shortcut_alt_space" => "Alt + Space",
                            _ => "",
                        };
                        self.action(
                            (key, i),
                            self.t(label).replace("{combo}", combo),
                            current == value,
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            select(this, value, w, cx);
                            cx.notify();
                        }))
                    })),
            )
    }

    fn status_key(&self, state: &str) -> &'static str {
        self.t(match state {
            "session" => "connection.key_session",
            "saved" => "connection.key_saved",
            _ => "connection.key_missing",
        })
    }
    fn session_option(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.check(
            "connection.key_session_option",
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

    pub(super) fn settings_view(&self, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let form = self.form();
        let body = match form.tab {
            Tab::Connections => self.connections(w, cx),
            Tab::General => self.general(cx),
            Tab::Voice => self.audio_preferences(cx),
            Tab::Tools => self.tools(cx),
            Tab::Updates => self.update_preferences(cx),
            Tab::Commands => self.commands_screen(cx),
            Tab::Skills => self.skills_screen(cx),
        };
        let tabs = [
            Tab::Connections,
            Tab::Commands,
            Tab::Skills,
            Tab::Tools,
            Tab::Voice,
            Tab::General,
            Tab::Updates,
        ];
        let tight = w.viewport_size().width < px(620.);
        column()
            .id("settings-view")
            .track_focus(&self.feed_focus)
            .size_full()
            .max_w(px(840.))
            .p(px(if tight { 10. } else { 18. }))
            .gap(px(10.))
            .text_size(px(14.))
            .child(
                row()
                    .flex_shrink_0()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child(self.t("app.settings")),
                    )
                    .when(self.pending, |v| {
                        v.child(self.hint(self.t("voice.loading")))
                    })
                    .child(
                        p.button("close-settings", self.t("app.close"))
                            .child(icon("x", 16.))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.navigate(Destination::Panel, w, cx)
                            })),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .flex_shrink_0()
                    .gap(px(2.))
                    .rounded(px(12.))
                    .bg(p.raised)
                    .p(px(3.))
                    .children(tabs.into_iter().map(|tab| {
                        let label = self.t(tab.label());
                        p.button(tab.label(), label)
                            .flex_grow(1.)
                            .px(px(6.))
                            .h(px(29.))
                            .rounded(px(9.))
                            .text_size(px(12.))
                            .when(tab == form.tab, |b| b.bg(p.layer).text_color(p.text))
                            .child(label)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if this.form().tab != tab {
                                    this.navigate(Destination::Tab(tab), w, cx)
                                }
                            }))
                    })),
            )
            .child(
                column()
                    .id(form.tab.label())
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&form.scroll)
                    .overflow_y_scroll()
                    .px(px(5.))
                    .pb(px(22.))
                    .child(body),
            )
            .when(self.notice.is_some(), |d| d.child(self.banner(cx)))
            .child(
                row()
                    .flex_shrink_0()
                    .w_full()
                    .gap(px(6.))
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(p.border)
                    .child(
                        p.button("quit", self.t("native.quit"))
                            .child(icon("power", 15.))
                            .px(px(5.))
                            .when(!tight, |b| b.child(self.t("native.quit")))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.navigate(Destination::Quit, w, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        p.button("close", self.t("app.close"))
                            .px(px(8.))
                            .child(self.t("app.close"))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.navigate(Destination::Panel, w, cx)
                            })),
                    )
                    .when(form.tab == Tab::Connections, |d| {
                        d.child(
                            self.primary("save-profile", "connection.save").on_click(
                                cx.listener(|this, _, w, cx| this.save_profile(None, w, cx)),
                            ),
                        )
                    })
                    .when(form.tab == Tab::Voice, |d| {
                        d.child(
                            self.primary("save-audio", "voice.save").on_click(
                                cx.listener(|this, _, w, cx| this.save_audio(None, w, cx)),
                            ),
                        )
                    })
                    .when(form.tab == Tab::Tools && self.profile().is_some(), |d| {
                        d.child(
                            self.primary("save-tools", "tools.save").on_click(
                                cx.listener(|this, _, w, cx| this.save_tools(None, w, cx)),
                            ),
                        )
                    })
                    .when(form.command.is_some() || form.skill.is_some(), |d| {
                        d.child(
                            self.primary("save-entry", "app.save").on_click(
                                cx.listener(|this, _, w, cx| this.save_entry(None, w, cx)),
                            ),
                        )
                    }),
            )
    }
}

fn stack() -> Div {
    column().flex_shrink_0().w_full().gap(px(12.))
}
fn line() -> Div {
    row().w_full().flex_shrink_0().gap(px(6.)).flex_wrap()
}
