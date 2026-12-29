mod attachments;
mod composer;
mod feed;
mod menus;
mod settings;
mod voice;
use settings::{Form, Tab};
use velt_core::audio::{VoiceMode, VoicePhase, VoiceSnapshot};

use crate::{WindowControl, engine::Engine, instance::Launch, style::*};
use gpui_kit::{
    component::input::{InputEvent, InputState, TextareaState},
    prelude::*,
    *,
};
use std::{rc::Rc, time::Duration};
use velt_core::{
    commands::CommandView,
    config::{ProfileView, SettingsView},
    locale::Language,
    session::{Ask, ChatChange, Snapshot},
    skills::SkillSummary,
};

pub fn can_compact(settings: &SettingsView, session: &Snapshot) -> bool {
    !settings.profiles.is_empty()
        && session.turns.is_empty()
        && session.attachments.is_empty()
        && !session.draft.contains('\n')
        && session.draft.chars().count() <= 22
}

// Mirrors the routes used by velt-core's session planner. A saved preference
// alone doesn't mean the current model can actually search.
fn search_available(settings: &SettingsView, has_image: bool) -> bool {
    let Some(profile) = settings
        .profiles
        .iter()
        .find(|p| p.profile.id == settings.selected_profile)
    else {
        return false;
    };
    let profile = &profile.profile;
    let cap = &profile.capabilities;
    let vision = has_image && cap.vision;
    let service = profile.tools.search_provider;
    (service.is_none()
        && profile.provider.supports_hosted_search()
        && cap.hosted_search
        && (!vision || cap.vision_search))
        || (cap.functions
            && (!vision || cap.vision_functions)
            && settings
                .search_key_states
                .get(&service.unwrap_or_default())
                .is_some_and(|s| *s != "missing"))
}

fn stacked(settings: &SettingsView) -> bool {
    settings.language == Language::Spanish && !search_available(settings, false)
}

pub fn compact_height(settings: &SettingsView) -> f32 {
    let two_rows = stacked(settings);
    let extra = if two_rows { 48. } else { 0. };
    let two_lines =
        settings.language == Language::Spanish && settings.fish_audio_key_state != "missing";
    extra
        + if two_lines {
            129.
        } else if two_rows {
            121.
        } else {
            107.
        }
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Commands,
    Skills,
    Models,
    Settings,
}

enum Request {
    Ask,
    Retry,
    Regenerate(String),
}

pub struct Panel {
    engine: Rc<Engine>,
    settings: SettingsView,
    session: Snapshot,
    palette: Palette,
    input: Entity<TextareaState>,
    form: Option<Form>,
    voice: VoiceSnapshot,
    speech: voice::Interaction,
    pending: bool,
    preview: Option<(String, std::sync::Arc<Image>)>,
    menu: Option<Menu>,
    selected: usize,
    commands: Vec<CommandView>,
    skills: Vec<SkillSummary>,
    skill: Option<String>,
    references: Vec<String>,
    quick: bool,
    window_control: Option<WindowControl>,
    hidden: bool,
    panel_size: Size<Pixels>,
    busy: bool,
    reading: bool,
    notice: Option<String>,
    scroll: ScrollHandle,
    menu_scroll: ScrollHandle,
    feed_focus: FocusHandle,
    voice_focus: FocusHandle,
    _keys: Subscription,
    _changes: Task<()>,
}

impl Panel {
    pub fn new(
        engine: Rc<Engine>,
        changes: async_channel::Receiver<()>,
        quick: bool,
        launch: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        engine.shown();
        let settings = engine.assistant.config.view();
        let session = engine.assistant.snapshot();
        let palette = Palette::apply(settings.appearance, cx);
        let commands = engine.assistant.list_commands();
        let skills = engine.assistant.skills.list(&settings.disabled_skills);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .submit_on_enter(true)
                .default_value(session.draft.clone())
        });
        cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.changed(window, cx),
                InputEvent::PressEnter { shift: false, .. } => this.enter(window, cx),
                _ => cx.notify(),
            },
        )
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.release_voice(true, window, cx);
            }
            if !window.is_window_active() && this.can_auto_hide(cx) {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if !window.is_window_active() && this.can_auto_hide(cx) {
                            this.hide(window, cx);
                        }
                    });
                })
                .detach();
            }
        })
        .detach();
        let task = cx.spawn_in(window, async move |this, cx| {
            while changes.recv().await.is_ok() {
                if this
                    .update_in(cx, |this, window, cx| {
                        // An audio frame should not clone the entire conversation.
                        if this
                            .engine
                            .chat_dirty
                            .swap(false, std::sync::atomic::Ordering::AcqRel)
                        {
                            this.refresh(window, cx);
                        } else {
                            this.sync_voice(window, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
            }
        });
        // Input actions consume Tab, arrows and Ctrl+. before raw key handlers.
        // Intercept panel commands only, leaving editing and composition to the kit.
        let view = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let _ = view.update(cx, |this, cx| this.key_down(event, window, cx));
        });
        let window_control = WindowControl::open(window);
        if settings.always_on_top
            && let Some(window_control) = &window_control
        {
            let _ = window_control.pin(true);
        }
        let pad = gpui_kit::component::window_paddings(window);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = weak.update(cx, |this, cx| this.hide(window, cx));
            false
        });
        let voice = engine.audio.snapshot();
        let mut panel = Self {
            engine,
            settings,
            session,
            palette,
            input,
            form: None,
            voice,
            speech: Default::default(),
            pending: false,
            preview: None,
            menu: None,
            selected: 0,
            commands,
            skills,
            skill: None,
            references: Vec::new(),
            quick,
            window_control,
            hidden: false,
            panel_size: size(
                px(704.) + pad.left + pad.right,
                px(520.) + pad.top + pad.bottom,
            ),
            busy: false,
            reading: false,
            notice: None,
            scroll: ScrollHandle::new(),
            menu_scroll: ScrollHandle::new(),
            feed_focus: cx.focus_handle(),
            voice_focus: cx.focus_handle(),
            _keys: keys,
            _changes: task,
        };
        panel.placeholder(window, cx);
        panel.focus(window, cx);
        panel.scroll.scroll_to_bottom();
        panel.activate(launch, window, cx);
        panel
    }

    fn t(&self, key: &'static str) -> &'static str {
        self.settings.language.text(key)
    }

    fn localized(&self, en: &'static str, es: &'static str) -> &'static str {
        if self.settings.language == Language::Spanish {
            es
        } else {
            en
        }
    }

    fn profile(&self) -> Option<&ProfileView> {
        self.settings
            .profiles
            .iter()
            .find(|v| v.profile.id == self.settings.selected_profile)
    }

    fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    fn can_auto_hide(&self, cx: &App) -> bool {
        !self.hidden
            && self.settings.hide_on_blur
            && !self.settings.always_on_top
            && self.menu.is_none()
            && self.session.active_id.is_none()
            && self.session.attachments.is_empty()
            && !self.busy
            && !self.pending
            && self.voice.mode == VoiceMode::Idle
            && self.text(cx).is_empty()
            && self.skill.is_none()
            && self.preview.is_none()
    }

    fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |field, cx| field.focus(window, cx));
    }

    fn placeholder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let key = if self.profile().is_none() {
            "app.setup_draft"
        } else if self.quick {
            "app.launcher_placeholder"
        } else if !self.session.turns.is_empty() {
            "app.follow_up_hint"
        } else if window.viewport_size().width < px(540.) {
            "app.ask_short"
        } else {
            "app.ask"
        };
        self.input.update(cx, |field, cx| {
            field.set_placeholder(self.t(key), window, cx)
        });
    }

    fn set_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.engine.assistant.save_draft(text.clone());
        self.input.update(cx, |field, cx| {
            let end = text.len();
            field.set_value(text, window, cx);
            field.set_selected_range(end..end, cx);
            field.focus(window, cx);
        });
        self.menu = None;
        self.selected = 0;
        cx.notify();
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text(cx);
        self.engine.assistant.save_draft(text.clone());
        self.notice = None;
        self.selected = 0;
        self.menu = if text.starts_with('#') && !text.contains(char::is_whitespace) {
            Some(Menu::Commands)
        } else if (text.starts_with('/') || text.starts_with('@'))
            && !text.contains(char::is_whitespace)
        {
            Some(Menu::Skills)
        } else {
            None
        };
        if self.quick && (text.contains('\n') || self.menu.is_some() || text.chars().count() > 22) {
            self.expand(window, cx);
        }
        cx.notify();
    }

    fn expand(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick {
            self.quick = false;
            window.resize(self.panel_size);
            self.placeholder(window, cx);
            cx.notify();
        }
    }

    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.dismiss(window, cx);
        }
        self.release_voice(true, window, cx);
        self.engine.hidden();
        self.reading = false;
        self.preview = None;
        self.notice = None;
        if self
            .window_control
            .as_ref()
            .is_some_and(|x| x.visible(false).is_ok())
        {
            self.hidden = true;
            if !self.quick {
                self.panel_size = window.viewport_size();
                if self.engine.audio.snapshot().mode == VoiceMode::Idle
                    && can_compact(&self.settings, &self.engine.assistant.snapshot())
                    && self.skill.is_none()
                {
                    self.quick = true;
                    let pad = gpui_kit::component::window_paddings(window);
                    window.resize(size(
                        px(704.) + pad.left + pad.right,
                        px(compact_height(&self.settings)) + pad.top + pad.bottom,
                    ));
                    self.placeholder(window, cx);
                }
            }
            cx.notify();
        } else {
            // A Wayland surface must be recreated. The session lives in Engine.
            window.remove_window();
        }
    }

    pub fn reveal(&mut self, mode: Launch, window: &mut Window, cx: &mut Context<Self>) {
        if !self.hidden && mode == Launch::Quick && window.is_window_active() {
            self.hide(window, cx);
        } else {
            if mode != Launch::Quick {
                self.expand(window, cx);
            }
            if self.hidden
                && let Some(window_control) = &self.window_control
            {
                if let Err(err) = window_control.visible(true) {
                    eprintln!("Could not show the native panel: {err}");
                    window.remove_window();
                    return;
                }
                self.hidden = false;
                if self.settings.always_on_top {
                    let _ = window_control.pin(true);
                }
                window.refresh();
            }
            self.engine.shown();
            window.activate_window();
            if self.menu != Some(Menu::Settings) {
                self.focus(window, cx);
            }
            self.activate(mode, window, cx);
        }
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_voice(window, cx);
        let next = self.engine.assistant.snapshot();
        let following = self.scroll.max_offset().y + self.scroll.offset().y <= px(64.);
        let new_turn = next.turns.len() > self.session.turns.len();
        let changed = self.session.turns.is_empty() != next.turns.is_empty();
        self.session = next;
        if changed {
            self.placeholder(window, cx);
        }
        if new_turn || (following && !self.settings.hold_answer_start) {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn change_chat(&mut self, change: ChatChange, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.engine.audio.on_new_chat(&self.engine.host);
        let result = self.engine.assistant.change_chat(change, self.text(cx));
        self.accept_change(result, window, cx);
    }

    fn accept_change(
        &mut self,
        result: velt_core::Result<Snapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(session) => {
                self.settings = self.engine.assistant.config.view();
                self.set_text(session.draft.clone(), window, cx);
                self.session = session;
                self.placeholder(window, cx);
                self.reading = false;
                self.skill = None;
                self.references.clear();
                self.notice = None;
                self.scroll.scroll_to_bottom();
            }
            Err(err) => self.notice = Some(err.0.render(self.settings.language)),
        }
        cx.notify();
    }

    fn can_send(&self, cx: &App) -> bool {
        !self.busy
            && !self.speech.capturing()
            && !matches!(self.voice.mode, VoiceMode::Call | VoiceMode::Dictation)
            && self.session.active_id.is_none()
            && (!self.input.read(cx).value().trim().is_empty()
                || !self.session.attachments.is_empty())
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.menu,
            Some(Menu::Skills | Menu::Commands | Menu::Models)
        ) {
            self.choose(self.selected, window, cx);
        } else if self.can_send(cx) {
            self.request(Request::Ask, window, cx);
        }
    }

    fn request(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.session.active_id.is_some() {
            return;
        }
        self.expand(window, cx);
        self.engine.audio.stop_speech(&self.engine.host);
        if self.profile().is_none() {
            self.open_menu(Menu::Settings, window, cx);
            return;
        }
        self.busy = true;
        self.notice = None;
        self.menu = None;
        let sending = matches!(request, Request::Ask);
        let question = self.text(cx);
        let ask = Ask {
            profile_id: self.settings.selected_profile.clone(),
            question: question.clone(),
            skill: self.skill.clone(),
            references: self.references.clone(),
            voice_mode: false,
            spoken_ms: None,
        };
        let assistant = self.engine.assistant.clone();
        let task = self.engine.runtime.spawn(async move {
            match request {
                Request::Ask => assistant.ask(ask).await,
                Request::Retry => assistant.retry(false).await,
                Request::Regenerate(id) => assistant.regenerate(id).await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(_)) => {
                        if sending {
                            // Retain any edits made while a provider or keyring was opening.
                            if this.text(cx) == question {
                                this.set_text(String::new(), window, cx);
                            }
                            this.skill = None;
                            this.references.clear();
                        }
                        this.commands = this.engine.assistant.list_commands();
                        this.scroll.scroll_to_bottom();
                    }
                    Ok(Err(err)) => this.notice = Some(err.0.render(this.settings.language)),
                    Err(_) => this.notice = Some(this.t("error.turn_prepare").to_owned()),
                }
                this.refresh(window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.engine.assistant.stop();
        self.refresh(window, cx);
    }

    fn key_down(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let ctrl = key.modifiers.control;
        if self.preview.is_some() && key.key != "escape" && !(ctrl && key.key == "q") {
            return;
        }
        if self.menu.is_none() && self.voice_key(&event.keystroke, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match key.key.as_str() {
            "escape" => {
                if self.preview.take().is_some() {
                    self.focus(window, cx);
                } else if self.menu.is_some() {
                    self.dismiss(window, cx);
                } else if self.reading {
                    self.reading = false;
                    self.focus(window, cx);
                } else if self.notice.take().is_none() {
                    self.hide(window, cx);
                }
            }
            "q" if ctrl => {
                let _ = self.engine.launch.try_send(Launch::Quit);
            }
            "," if ctrl => self.open_menu(Menu::Settings, window, cx),
            "j" if ctrl => self.expand(window, cx),
            "n" if ctrl && self.menu.is_none() => {
                if !self.session.turns.is_empty()
                    || !self.text(cx).is_empty()
                    || self.skill.is_some()
                    || !self.session.attachments.is_empty()
                {
                    self.change_chat(ChatChange::New, window, cx);
                }
            }
            "o" if ctrl && self.menu.is_none() => self.pick_files(window, cx),
            "." if ctrl && self.menu.is_none() => self.stop(window, cx),
            "c" if ctrl && key.modifiers.shift && self.menu.is_none() => {
                if let Some(turn) = self
                    .session
                    .turns
                    .iter()
                    .rev()
                    .find(|t| t.state == "complete")
                {
                    self.copy(turn.answer.clone(), cx);
                }
            }
            "up" | "down"
                if matches!(
                    self.menu,
                    Some(Menu::Commands | Menu::Skills | Menu::Models)
                ) =>
            {
                let count = self.options(cx).len().max(1);
                self.selected =
                    (self.selected + if key.key == "up" { count - 1 } else { 1 }) % count;
                self.menu_scroll.scroll_to_item(self.selected);
            }
            "tab" if matches!(self.menu, Some(Menu::Commands | Menu::Skills)) => {
                self.choose(self.selected, window, cx);
            }
            "f6" if !self.session.turns.is_empty() && self.menu.is_none() => {
                self.toggle_reading(window, cx)
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}
