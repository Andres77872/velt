use super::*;
use std::path::PathBuf;
use velt_core::attachments::{self, Attachment, MAX_ATTACHMENTS, MAX_IMPORT_BYTES};

impl Panel {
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

    pub(super) fn paste(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    if image.bytes.len() > MAX_IMPORT_BYTES {
                        self.notice = Some(self.t("error.source_image_size").into());
                        cx.notify();
                        return true;
                    }
                    let bytes = image.bytes.clone();
                    let name = self.t("native.screenshot");
                    self.attach(
                        move || attachments::from_image(name, bytes).map(|a| vec![a]),
                        window,
                        cx,
                    );
                    return true;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.attach_paths(paths.paths().to_vec(), window, cx);
                    return true;
                }
                ClipboardEntry::String(_) => {}
            }
        }
        if let Some(text) = item.text() {
            let field = self.input.read(cx);
            let range = field.selected_range();
            let remaining = field.value().chars().count() - field.value()[range].chars().count();
            if remaining + text.chars().count() > 16_000 {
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
                this.notice = result.err().map(|e| e.0.render(this.settings.language));
                this.refresh(window, cx);
                this.focus(window, cx);
            });
        })
        .detach();
        cx.notify();
    }
}
