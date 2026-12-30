//! Structured editing is limited to single-line YAML fields. Complex front
//! matter stays in raw Markdown so toggling the editor never drops metadata.
use super::*;
use gpui_kit::component::input::Textarea;

struct Document {
    name: String,
    description: String,
    extra: Vec<String>,
    body: String,
}

fn scalar(value: &str) -> Option<String> {
    let v = value.trim();
    if v.starts_with('"') {
        return serde_json::from_str(v).ok();
    }
    if v.starts_with('\'') {
        return v
            .strip_prefix('\'')?
            .strip_suffix('\'')
            .map(|s| s.replace("''", "'"));
    }
    if v.starts_with(['>', '|', '[', '{', '&', '*', '!', '#']) || v.contains(" #") {
        return None;
    }
    Some(v.to_owned())
}

impl Document {
    fn parse(text: &str) -> Option<Self> {
        let normalized = text
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let mut lines = normalized.strip_prefix("---\n")?.split_inclusive('\n');
        let (mut name, mut description, mut extra) = (None, None, Vec::new());
        loop {
            let line = lines.next()?.trim_end();
            if line == "---" {
                break;
            }
            if line.is_empty() {
                continue;
            }
            let (key, value) = line.split_once(':')?;
            if key.is_empty()
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            {
                return None;
            }
            match key {
                "name" if name.is_none() => name = Some(scalar(value)?),
                "description" if description.is_none() => description = Some(scalar(value)?),
                "name" | "description" => return None,
                _ => extra.push(line.to_owned()),
            }
        }
        Some(Self {
            name: name?,
            description: description?,
            extra,
            body: lines
                .collect::<String>()
                .trim_start_matches('\n')
                .to_owned(),
        })
    }

    fn markdown(&self) -> String {
        let mut output = format!(
            "---\nname: {}\ndescription: {}\n",
            serde_json::Value::String(self.name.trim().into()),
            serde_json::Value::String(self.description.trim().into())
        );
        for field in &self.extra {
            output.push_str(field);
            output.push('\n');
        }
        output.push_str("---\n\n");
        output.push_str(self.body.trim_start_matches('\n'));
        output
    }
}

impl Form {
    pub(super) fn skill_markdown(&self, cx: &App) -> String {
        let body = self.body.as_ref().unwrap().read(cx).value().to_string();
        if let Some(extra) = &self.skill_extra {
            Document {
                name: self.value("skill-name", cx),
                description: self.value("skill-description", cx),
                extra: extra.clone(),
                body,
            }
            .markdown()
        } else {
            body
        }
    }

    pub(super) fn skill_input(
        &mut self,
        markdown: String,
        structured: bool,
        w: &mut Window,
        cx: &mut Context<Panel>,
    ) {
        let parsed = if structured {
            Document::parse(&markdown)
        } else {
            None
        };
        let text = if let Some(doc) = parsed {
            self.set("skill-name", &doc.name, w, cx);
            self.set("skill-description", &doc.description, w, cx);
            self.skill_extra = Some(doc.extra);
            doc.body
        } else {
            self.skill_extra = None;
            markdown
        };
        let editor = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(7, 18)
                .default_value(text)
        });
        if self.skill_extra.is_some() && self.skill.as_ref().is_some_and(|(_, rev)| rev.is_none()) {
            self.fields["skill-name"].update(cx, |field, cx| field.focus(w, cx));
        } else {
            editor.update(cx, |field, cx| field.focus(w, cx));
        }
        self.body = Some(editor);
        self.scroll.set_offset(Point::default());
    }
}

impl Panel {
    pub(super) fn skill_editor(&self, existing: bool, cx: &mut Context<Self>) -> Div {
        let f = self.form();
        let structured = f.skill_extra.is_some();
        stack()
            .child(line().child(self.back_button(cx)).children(
                [(true, "skill.mode_structured"), (false, "skill.mode_raw")].map(|(mode, key)| {
                    self.action(key, self.t(key), mode == structured)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if mode == structured {
                                return;
                            }
                            let text = this.form().skill_markdown(cx);
                            this.edit().skill_input(text, mode, w, cx);
                            this.notice = (mode && this.form().skill_extra.is_none())
                                .then(|| this.t("skill.raw_fallback").into());
                            cx.notify();
                        }))
                }),
            ))
            .when(structured, |v| {
                v.when(existing, |v| {
                    v.child(self.form().value("skill-name", cx))
                        .child(self.hint(self.t("skill.name_readonly_hint")))
                })
                .when(!existing, |v| {
                    v.child(self.field("skill-name", "skill.name_label"))
                        .child(self.hint(self.t("skill.name_hint")))
                })
                .child(self.field("skill-description", "skill.description_label"))
                .child(self.t("skill.body_label"))
            })
            .child(Textarea::new(f.body.as_ref().unwrap()).aria_label(self.t("skill.body_label")))
            .child(self.hint(self.t("skill.instructions")))
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, Language};

    #[test]
    fn both_builtin_starters_round_trip_through_the_structured_editor() {
        for language in [Language::English, Language::Spanish] {
            let starter = language.text("skill.starter");
            let first = Document::parse(starter).unwrap();
            let edited = first.markdown();
            let restored = Document::parse(&edited).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let library = velt_core::skills::Skills::new(dir.path().join("skills"));
            let saved = library.save(&edited, None, true).unwrap();
            assert_eq!(saved.name, first.name);
            assert_eq!(saved.description, first.description);
            assert_eq!(restored.body, first.body);
        }
    }
}
