mod attachments;
mod composer;
mod feed;
mod keys;
use crate::style::scaled as px;
use keys::Capture;
mod menus;
mod notice;
use notice::{Notice, Recovery};
mod ranking;
mod review;
pub(crate) use review::Editors;
mod settings;
mod voice;
use settings::{Destination, Form, Tab};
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
    config::{Appearance, ProfileView, SettingsView, TextSize},
    locale::Language,
    session::{Ask, ChatChange, Snapshot},
    skills::SkillSummary,
};

/// The quick entry holds one line of text and one row of controls.
pub const COMPACT_HEIGHT: f32 = 104.;

/// Whether the draft still fits on the single line of the quick entry.
fn fits_line(settings: &SettingsView, text: &str) -> bool {
    let room = match settings.text_size {
        TextSize::Standard => 64,
        TextSize::Large => 56,
        TextSize::Larger => 50,
    };
    // East Asian glyphs take about two columns.
    let columns = text
        .chars()
        .map(|c| if c >= '\u{1100}' { 2 } else { 1 })
        .sum::<usize>();
    !text.contains('\n') && columns <= room
}

pub fn can_compact(settings: &SettingsView, session: &Snapshot) -> bool {
    !settings.profiles.is_empty()
        && session.turns.is_empty()
        && session.attachments.is_empty()
        && fits_line(settings, &session.draft)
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

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Commands,
    Attach,
    Skills,
    Models,
    Settings,
}

#[derive(Clone)]
enum Request {
    Ask,
    Retry(bool),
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
    review: Option<review::Review>,
    help: Option<keys::Guide>,
    clipboard: crate::clipboard::Formats,
    clipboard_task: Option<Task<()>>,
    capture: Option<Capture>,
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
    open_steps: std::collections::HashSet<String>,
    long_questions: std::collections::HashSet<String>,
    follow_paused: bool,
    copied: Option<String>,
    copied_task: Option<Task<()>>,
    notice: Option<Notice>,
    scroll: ScrollHandle,
    menu_scroll: ScrollHandle,
    feed_focus: FocusHandle,
    dialog_focus: FocusHandle,
    voice_focus: FocusHandle,
    revealed: Rc<std::cell::RefCell<Option<FocusHandle>>>,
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
        cx.observe_window_appearance(window, |this, _, cx| {
            if this.settings.appearance == Appearance::System {
                this.palette = Palette::apply(Appearance::System, cx);
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh_clipboard_formats(window, cx);
            }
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
        let follow_paused = settings.hold_answer_start;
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
            review: None,
            help: None,
            clipboard: Default::default(),
            clipboard_task: None,
            capture: None,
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
            open_steps: Default::default(),
            long_questions: Default::default(),
            follow_paused,
            copied: None,
            copied_task: None,
            notice: None,
            scroll: ScrollHandle::new(),
            menu_scroll: ScrollHandle::new(),
            feed_focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            voice_focus: cx.focus_handle(),
            revealed: Default::default(),
            _keys: keys,
            _changes: task,
        };
        panel.placeholder(window, cx);
        panel.focus(window, cx);
        panel.restore_editor(cx);
        panel.activate(launch, window, cx);
        panel.refresh_clipboard_formats(window, cx);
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
            && self.review.is_none()
            && self.help.is_none()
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
        } else if text.starts_with(['/', '@']) && !text.contains(char::is_whitespace) {
            Some(if text.starts_with('/') {
                Menu::Skills
            } else {
                Menu::Attach
            })
        } else {
            None
        };
        if self.quick && (self.menu.is_some() || !fits_line(&self.settings, &text)) {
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
        if self.form.is_some() {
            self.navigate(Destination::Hide, window, cx);
            return;
        }
        if self.menu.is_some() {
            self.dismiss(window, cx);
        }
        self.release_voice(true, window, cx);
        self.engine.hidden();
        self.reading = false;
        self.review = None;
        self.help = None;
        self.capture = None;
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
                        px(COMPACT_HEIGHT) + pad.top + pad.bottom,
                    ));
                    self.placeholder(window, cx);
                }
            }
            cx.notify();
        } else {
            self.remember_editor(cx);
            // A Wayland surface must be recreated. The session lives in Engine.
            window.remove_window();
        }
    }

    pub fn reveal(
        &mut self,
        mode: Launch,
        _token: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            #[cfg(target_os = "linux")]
            if let Some(token) = _token {
                crate::wayland::activate(window, token.to_owned());
            }
            if self.menu != Some(Menu::Settings) {
                self.focus(window, cx);
            }
            self.activate(mode, window, cx);
        }
    }

    fn near_end(&self) -> bool {
        self.scroll.max_offset().y + self.scroll.offset().y <= px(64.)
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_voice(window, cx);
        let next = self.engine.assistant.snapshot();
        let following = self.near_end() && !self.follow_paused;
        let new_turn = next
            .turns
            .last()
            .is_some_and(|last| self.session.turns.last().is_none_or(|t| last.id != t.id));
        if new_turn {
            self.follow_paused = self.settings.hold_answer_start;
            self.open_steps
                .retain(|id| next.turns.iter().any(|t| t.id == *id));
            self.long_questions
                .retain(|id| next.turns.iter().any(|t| t.id == *id));
        }
        let changed = self.session.turns.is_empty() != next.turns.is_empty();
        let attachments_changed =
            self.session.attachments.is_empty() != next.attachments.is_empty();
        self.session = next;
        if attachments_changed {
            self.size_call(window);
        }
        if changed {
            self.placeholder(window, cx);
        }
        if new_turn || following {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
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
                self.open_steps.clear();
                self.long_questions.clear();
                self.follow_paused = self.settings.hold_answer_start;
                self.placeholder(window, cx);
                self.reading = false;
                self.skill = None;
                self.references.clear();
                self.notice = None;
                self.scroll.scroll_to_bottom();
            }
            Err(err) => self.notice = Some(Notice::error(&err.0, self.settings.language)),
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
            Some(Menu::Attach | Menu::Skills | Menu::Commands | Menu::Models)
        ) {
            self.choose(self.selected, true, window, cx);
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
        let recovery = request.clone();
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
                Request::Retry(without_search) => assistant.retry(without_search).await,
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
                    Ok(Err(err)) => {
                        this.notice = Some(Notice::request_error(
                            &err.0,
                            this.settings.language,
                            recovery,
                        ))
                    }
                    Err(_) => this.notice = Some(this.t("error.turn_prepare").into()),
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
        let ctrl = key.modifiers.control || (cfg!(target_os = "macos") && key.modifiers.platform);
        if ctrl && matches!(key.key.as_str(), "c" | "x") {
            self.refresh_clipboard_formats(window, cx);
        }
        // The content behind a dialog stays visible but must not take the focus.
        if key.key == "tab" && !ctrl && (self.review.is_some() || self.help.is_some()) {
            self.cycle_dialog(key.modifiers.shift, window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.preview.is_some() || self.review.is_some() {
            if key.key == "escape" || (ctrl && key.key == "q") {
                self.panel_key(key, ctrl, window, cx);
            } else if key.key == "enter" && self.dialog_focus.is_focused(window) {
                self.confirm_review(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        let help = key.key == "f1"
            || (ctrl && (key.key == "?" || (key.key == "/" && key.modifiers.shift)));
        if self.capture_key(key, window, cx) {
            // The recorder consumes this key without running the associated action.
        } else if help || (self.help.is_some() && key.key == "escape") {
            self.toggle_help(window, cx);
        } else if self.help.is_some() {
            if !self.guide_key(key, window, cx) {
                return;
            }
        } else if ctrl && matches!(key.key.as_str(), "=" | "+" | "-" | "0") {
            adjust_zoom(match key.key.as_str() {
                "-" => -1,
                "0" => 0,
                _ => 1,
            });
            self.expand(window, cx);
            window.set_rem_size(px(16.));
            window.refresh();
        } else if self.menu.is_none() && self.voice_key(&event.keystroke, window, cx) {
            // Voice controls have priority over composer commands.
        } else {
            self.panel_key(key, ctrl, window, cx);
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn cycle_dialog(&self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Bounded by the controls a settings screen can show behind the dialog.
        for _ in 0..512 {
            if back {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if self.dialog_focus.contains_focused(window, cx) {
                break;
            }
        }
        cx.notify();
    }

    fn panel_key(
        &mut self,
        key: &Keystroke,
        ctrl: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if key.key == "escape" && (self.review.is_some() || self.preview.is_some()) {
            self.preview = None;
            self.close_review(window, cx);
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match key.key.as_str() {
            "escape" => {
                if self.menu == Some(Menu::Settings) {
                    self.navigate(Destination::Panel, window, cx);
                } else if self.menu.is_some() {
                    self.dismiss(window, cx);
                } else if self.reading {
                    self.reading = false;
                    self.focus(window, cx);
                } else if self.notice.take().is_none() {
                    self.hide(window, cx);
                }
            }
            "q" if ctrl => self.navigate(Destination::Quit, window, cx),
            "," if ctrl && self.menu == Some(Menu::Settings) => {
                self.navigate(Destination::Panel, window, cx)
            }
            "," if ctrl => self.open_menu(Menu::Settings, window, cx),
            "j" if ctrl => self.expand(window, cx),
            "n" if ctrl && self.menu.is_none() => {
                if !self.session.turns.is_empty()
                    || !self.text(cx).is_empty()
                    || self.skill.is_some()
                    || !self.session.attachments.is_empty()
                {
                    self.review_new(window, cx);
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
            "down"
                if key.modifiers.alt
                    && self.menu.is_some()
                    && self.menu != Some(Menu::Settings) =>
            {
                self.feed_focus.focus(window, cx);
            }
            "up" | "tab"
                if self.feed_focus.is_focused(window)
                    && self.menu.is_some()
                    && self.menu != Some(Menu::Settings)
                    && ((key.key == "up" && key.modifiers.alt)
                        || (key.key == "tab" && key.modifiers.shift)) =>
            {
                self.focus(window, cx);
            }
            "enter"
                if self.feed_focus.is_focused(window)
                    && self.menu.is_some()
                    && self.menu != Some(Menu::Settings) =>
            {
                self.choose(self.selected, true, window, cx);
            }
            "up" | "down" | "home" | "end"
                if matches!(
                    self.menu,
                    Some(Menu::Attach | Menu::Commands | Menu::Skills | Menu::Models)
                ) =>
            {
                let count = self.options(cx).len().max(1);
                self.selected = match key.key.as_str() {
                    "home" => 0,
                    "end" => count - 1,
                    "up" => (self.selected + count - 1) % count,
                    _ => (self.selected + 1) % count,
                };
                self.menu_scroll.scroll_to_item(self.selected);
            }
            "tab"
                if matches!(
                    self.menu,
                    Some(Menu::Attach | Menu::Commands | Menu::Skills)
                ) =>
            {
                self.choose(self.selected, false, window, cx);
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
