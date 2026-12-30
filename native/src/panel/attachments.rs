use super::*;
use std::path::PathBuf;
use velt_core::attachments::{self, Attachment, MAX_ATTACHMENTS, MAX_IMPORT_BYTES};

impl Panel {
    pub(super) fn refresh_clipboard_formats(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Coalesce focus and copy events. Dropping the last task also prevents a
        // delayed X11 reply from displacing a more recent offer.
        self.clipboard_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let Ok(Some(probe)) = this.update_in(cx, |this, w, cx| {
                if this.hidden || !w.is_window_active() {
                    return None;
                }
                Some(crate::clipboard::formats(w, cx))
            }) else {
                return;
            };
            let formats = probe.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if w.is_window_active() && this.clipboard != formats {
                    this.clipboard = formats;
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.expand(window, cx);
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(self.t("native.attach_title").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = dialog.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => this.attach_paths(paths, window, cx),
                    Ok(Ok(None)) => {}
                    _ => this.notice = Some(this.t("error.local_file").into()),
                }
                this.focus(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn attach_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.attach(
            move || {
                if paths.len() > MAX_ATTACHMENTS {
                    return Err(velt_core::Error::message("error.attachment_limit"));
                }
                paths
                    .iter()
                    .map(|file| attachments::from_file(file))
                    .collect()
            },
            window,
            cx,
        );
    }

    /// Read data only after an explicit paste or a clipboard menu action.
    pub(super) fn attach_clipboard(
        &mut self,
        image: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        let read = cx.read_from_clipboard_async();
        cx.spawn_in(window, async move |this, cx| {
            let item = read.await.ok().flatten();
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                if image {
                    if let Some(item) = &item {
                        if this.paste_image(item, w, cx) {
                            return;
                        }
                        let file = item
                            .entries()
                            .iter()
                            .find_map(|entry| {
                                let ClipboardEntry::ExternalPaths(files) = entry else {
                                    return None;
                                };
                                files
                                    .paths()
                                    .iter()
                                    .find(|p| attachments::is_image_path(p))
                                    .cloned()
                            })
                            .or_else(|| {
                                item.text()
                                    .and_then(|uri| attachments::file_uri_to_path(uri.trim()))
                                    .filter(|p| attachments::is_image_path(p))
                            });
                        if let Some(path) = file {
                            this.attach_paths(vec![path], w, cx);
                            return;
                        }
                    }
                    this.notice = Some(this.t("error.clipboard_image").into());
                } else if let Some(text) = item.and_then(|i| i.text()).filter(|s| !s.is_empty()) {
                    let name = this.t("native.clipboard_text");
                    this.attach(
                        move || attachments::from_pasted_text(name, text).map(|item| vec![item]),
                        w,
                        cx,
                    );
                } else {
                    this.notice = Some(this.t("error.clipboard_text").into());
                }
                this.focus(w, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn paste_image(
        &mut self,
        item: &ClipboardItem,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        for entry in item.entries() {
            if let ClipboardEntry::Image(image) = entry {
                self.clipboard.image = false;
                if image.bytes.len() > MAX_IMPORT_BYTES {
                    self.notice = Some(self.t("error.source_image_size").into());
                    cx.notify();
                    return true;
                }
                let bytes = image.bytes.clone();
                let name = self.t("native.screenshot");
                self.attach(
                    move || attachments::from_image(name, bytes).map(|a| vec![a]),
                    w,
                    cx,
                );
                return true;
            }
        }
        false
    }

    pub(super) fn paste(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.paste_image(item, window, cx) {
            return true;
        }
        for entry in item.entries() {
            if let ClipboardEntry::ExternalPaths(paths) = entry {
                self.attach_paths(paths.paths().to_vec(), window, cx);
                return true;
            }
        }
        if let Some(text) = item.text() {
            let field = self.input.read(cx);
            let range = field.selected_range();
            let remaining = field.value().chars().count() - field.value()[range].chars().count();
            if remaining + text.chars().count() > velt_core::session::MAX_QUESTION {
                let name = self.t("native.clipboard_text");
                self.attach(
                    move || attachments::from_pasted_text(name, text).map(|a| vec![a]),
                    window,
                    cx,
                );
                return true;
            }
        }
        false
    }

    fn attach(
        &mut self,
        read: impl FnOnce() -> velt_core::Result<Vec<Attachment>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.expand(window, cx);
        let task = self.engine.runtime.spawn_blocking(read);
        cx.spawn_in(window, async move |this, cx| {
            let files = task
                .await
                .unwrap_or_else(|_| Err(velt_core::Error::message("error.local_file")));
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                let result = files.and_then(|files| this.engine.assistant.add_attachments(files));
                this.notice = result
                    .err()
                    .map(|e| Notice::error(&e.0, this.settings.language));
                this.refresh(window, cx);
                if this.voice.mode == VoiceMode::Call {
                    this.voice_focus.focus(window, cx);
                } else {
                    this.focus(window, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }
}
