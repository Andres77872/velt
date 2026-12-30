//! Keep unsaved form edits local until a navigation decision is accepted.
//! A checkpoint never includes a secret, even a temporary one.
use super::*;

#[derive(Clone)]
pub(in crate::panel) enum Destination {
    Panel,
    Tab(Tab),
    Profile(Box<Profile>),
    Hide,
    Quit,
}

#[derive(PartialEq)]
pub(super) struct Checkpoint {
    fields: HashMap<&'static str, String>,
    profile: Profile,
    audio: AudioSettings,
    clear: bool,
    key_source: Option<String>,
    command: Option<SaveCommandInput>,
    body: Option<String>,
}

impl Form {
    fn snapshot(&self, cx: &App) -> Checkpoint {
        let fields = self
            .fields
            .iter()
            .filter(|(id, _)| {
                !matches!(
                    **id,
                    "key"
                        | "query"
                        | "filter"
                        | "model-filter"
                        | "skill-name"
                        | "skill-description"
                )
            })
            .map(|(id, field)| (*id, field.read(cx).value().to_string()))
            .collect();
        let body = if self.skill.is_some() {
            Some(self.skill_markdown(cx))
        } else {
            self.body.as_ref().map(|v| v.read(cx).value().to_string())
        };
        Checkpoint {
            fields,
            profile: self.editing.clone(),
            audio: self.audio.clone(),
            clear: self.clear,
            key_source: self.key_source.clone(),
            command: self.command.clone(),
            body,
        }
    }

    pub(super) fn checkpoint(&mut self, cx: &App) {
        self.original = Some(self.snapshot(cx));
    }

    pub(super) fn changed(&self, cx: &App) -> bool {
        self.original
            .as_ref()
            .is_some_and(|saved| *saved != self.snapshot(cx))
            || !self.fields["key"].read(cx).value().is_empty()
    }
}

impl Panel {
    pub(in crate::panel) fn navigate(
        &mut self,
        to: Destination,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending {
            return;
        }
        if self.form.as_ref().is_some_and(|form| form.changed(cx)) {
            self.review_settings(to, w, cx);
        } else {
            self.finish_navigation(to, w, cx);
        }
    }

    pub(in crate::panel) fn finish_navigation(
        &mut self,
        to: Destination,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match to {
            Destination::Panel => self.dismiss(w, cx),
            Destination::Tab(tab) => self.settings_tab(tab, w, cx),
            Destination::Profile(profile) => {
                if self.form.is_none() {
                    self.settings_tab(Tab::Connections, w, cx);
                }
                self.menu = Some(Menu::Settings);
                let form = self.edit();
                // A new connection starts with its key. The model list needs it.
                let field = if profile.id.is_empty() {
                    "key"
                } else {
                    "model"
                };
                form.load_profile(*profile, w, cx);
                form.fields[field].update(cx, |s, cx| s.focus(w, cx));
                self.notice = None;
                cx.notify();
            }
            Destination::Hide => {
                self.dismiss(w, cx);
                self.hide(w, cx);
            }
            Destination::Quit => {
                let _ = self.engine.launch.try_send(Launch::Quit);
            }
        }
    }

    pub(in crate::panel) fn save_before_leaving(
        &mut self,
        to: Destination,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.form().tab {
            Tab::Connections => self.save_profile(Some(to), w, cx),
            Tab::Commands | Tab::Skills => self.save_entry(Some(to), w, cx),
            Tab::Voice => self.save_audio(Some(to), w, cx),
            Tab::Tools => self.save_tools(Some(to), w, cx),
            Tab::General => self.save_bindings(Some(to), w, cx),
            Tab::Updates => self.finish_navigation(to, w, cx),
        }
    }

    pub(super) fn save_bindings(
        &mut self,
        to: Option<Destination>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let f = self.form();
        let result = self.engine.shortcuts.save(
            &self.engine.assistant.config,
            f.value("quick", cx),
            f.value("call", cx),
        );
        if result.is_ok() {
            self.edit().checkpoint(cx);
        }
        let ok = result.is_ok();
        self.saved(
            result.map(|_| self.engine.assistant.config.view()),
            "general.shortcut_saved",
            cx,
        );
        if ok && let Some(to) = to {
            self.finish_navigation(to, w, cx);
        }
    }
}
