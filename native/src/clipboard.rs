//! The launcher may offer a clipboard action on focus. Inspect type names
//! only. Transferring the selection always requires an explicit user action.
use gpui_kit::{App, Task, Window};

#[derive(Default, Clone, Copy, PartialEq)]
pub struct Formats {
    pub image: bool,
    pub text: bool,
    pub unknown: bool,
}

#[cfg(target_os = "linux")]
impl Formats {
    pub fn offer(&mut self, mime: &str) {
        self.image |= mime.starts_with("image/");
        self.text |= mime.starts_with("text/plain")
            || matches!(mime, "UTF8_STRING" | "STRING" | "TEXT" | "COMPOUND_TEXT");
    }
}

#[cfg(target_os = "linux")]
pub fn formats(_: &Window, cx: &App) -> Task<Formats> {
    // GPUI owns wl_data_device. A second one can take the selection away
    // from text inputs on GNOME. Query TARGETS through X11/XWayland when
    // available. Pure Wayland keeps explicit Paste without reading data.
    if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) {
        cx.background_executor().spawn(async {
            x11_formats().unwrap_or(Formats {
                unknown: true,
                ..Default::default()
            })
        })
    } else {
        Task::ready(Formats {
            unknown: true,
            ..Default::default()
        })
    }
}

#[cfg(target_os = "linux")]
fn x11_formats() -> Option<Formats> {
    use std::time::{Duration, Instant};
    use x11rb::{
        connection::Connection,
        protocol::{
            Event,
            xproto::{AtomEnum, ConnectionExt, CreateWindowAux, WindowClass},
        },
    };
    // A temporary requestor never consumes any of GPUI's X events. Some
    // selection owners do not answer TARGETS, so bound the wait off-thread.
    let (conn, screen) = x11rb::connect(None).ok()?;
    let atom = |name| {
        conn.intern_atom(false, name)
            .ok()?
            .reply()
            .ok()
            .map(|a| a.atom)
    };
    let clipboard = atom(b"CLIPBOARD")?;
    if conn
        .get_selection_owner(clipboard)
        .ok()?
        .reply()
        .ok()?
        .owner
        == x11rb::NONE
    {
        return Some(Formats::default());
    }
    let targets = atom(b"TARGETS")?;
    let win = conn.generate_id().ok()?;
    conn.create_window(
        0,
        win,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new(),
    )
    .ok()?;
    conn.convert_selection(win, clipboard, targets, targets, x11rb::CURRENT_TIME)
        .ok()?;
    conn.flush().ok()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(250) {
        if let Some(Event::SelectionNotify(event)) = conn.poll_for_event().ok()? {
            if event.property != targets {
                return None;
            }
            let reply = conn
                .get_property(true, win, targets, AtomEnum::ATOM, 0, 256)
                .ok()?
                .reply()
                .ok()?;
            let names: Vec<_> = reply
                .value32()?
                .filter_map(|id| conn.get_atom_name(id).ok())
                .collect();
            let mut formats = Formats::default();
            for name in names {
                if let Ok(name) = name.reply() {
                    formats.offer(&String::from_utf8_lossy(&name.name));
                }
            }
            return Some(formats);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    None
}

#[cfg(windows)]
pub fn formats(_: &Window, _: &App) -> Task<Formats> {
    use windows::{
        Win32::System::{
            DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW},
            Ole::{CF_BITMAP, CF_DIB, CF_DIBV5, CF_TEXT, CF_UNICODETEXT},
        },
        core::w,
    };
    let available = |format| format != 0 && unsafe { IsClipboardFormatAvailable(format).is_ok() };
    Task::ready(Formats {
        image: [CF_BITMAP, CF_DIB, CF_DIBV5]
            .iter()
            .any(|f| available(u32::from(f.0)))
            || available(unsafe { RegisterClipboardFormatW(w!("PNG")) }),
        unknown: false,
        text: [CF_TEXT, CF_UNICODETEXT]
            .iter()
            .any(|f| available(u32::from(f.0))),
    })
}

#[cfg(target_os = "macos")]
pub fn formats(_: &Window, _: &App) -> Task<Formats> {
    use objc2::{
        ClassType, msg_send,
        rc::{Retained, autoreleasepool},
    };
    use objc2_app_kit::NSPasteboard;
    Task::ready(autoreleasepool(|_| {
        // Outside an interactive login the general pasteboard may be nil.
        let board: Option<Retained<NSPasteboard>> =
            unsafe { msg_send![NSPasteboard::class(), generalPasteboard] };
        let mut formats = Formats::default();
        if let Some(types) = board.and_then(|board| board.types()) {
            for kind in types.iter() {
                let kind = kind.to_string();
                formats.image |= matches!(
                    kind.as_str(),
                    "public.png" | "public.jpeg" | "public.tiff" | "public.heic"
                );
                formats.text |= kind == "public.utf8-plain-text";
            }
        }
        formats
    }))
}
