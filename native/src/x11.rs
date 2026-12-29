//! GPUI's Linux app.hide() is a no-op. On X11 the same native window can
//! be unmapped and mapped again. GPUI receives the normal X visibility events.
use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::{
    connection::Connection,
    protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask},
    rust_connection::RustConnection,
};

pub struct X11 {
    connection: RustConnection,
    window: u32,
    root: u32,
}

impl X11 {
    pub fn open(window: &Window) -> Option<Self> {
        let RawWindowHandle::Xcb(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots[screen].root;
        Some(Self {
            connection,
            window: handle.window.get(),
            root,
        })
    }

    pub fn visible(&self, show: bool) -> anyhow::Result<()> {
        if show {
            self.connection.map_window(self.window)?.check()?;
        } else {
            self.connection.unmap_window(self.window)?.check()?;
        }
        Ok(())
    }

    pub fn pin(&self, enabled: bool) -> anyhow::Result<()> {
        let atom = |name: &[u8]| -> anyhow::Result<_> {
            Ok(self.connection.intern_atom(false, name)?.reply()?.atom)
        };
        let event = ClientMessageEvent::new(
            32,
            self.window,
            atom(b"_NET_WM_STATE")?,
            [u32::from(enabled), atom(b"_NET_WM_STATE_ABOVE")?, 0, 1, 0],
        );
        self.connection
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT,
                event,
            )?
            .check()?;
        Ok(())
    }
}
