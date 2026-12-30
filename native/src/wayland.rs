//! Scoped access to the display and surface already owned by GPUI.
use gpui_kit::Window;
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle, WaylandWindowHandle};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    backend::Backend,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_keyboard, wl_registry, wl_seat},
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

#[derive(Default)]
struct Focus {
    surface: usize,
    keyboard: bool,
    right: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Focus {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Focus {
    fn event(
        this: &mut Self,
        _: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            this.keyboard = capabilities
                .into_result()
                .is_ok_and(|c| c.contains(wl_seat::Capability::Keyboard));
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Focus {
    fn event(
        this: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // A new keyboard object receives an Enter snapshot for this client's
        // focused surface. No global input hook or background stream.
        const KEY_RIGHTCTRL: u32 = 97;
        if let wl_keyboard::Event::Enter { surface, keys, .. } = event
            && surface.id().as_ptr() as usize == this.surface
        {
            this.right = keys
                .as_chunks::<4>()
                .0
                .iter()
                .any(|k| *k == KEY_RIGHTCTRL.to_ne_bytes());
        }
    }
}

pub fn right_ctrl_pressed(window: &Window, surface: WaylandWindowHandle) -> Option<bool> {
    let handle = HasDisplayHandle::display_handle(window).ok()?;
    let RawDisplayHandle::Wayland(display) = handle.as_raw() else {
        return None;
    };
    // The guest backend never owns the connection. All its proxies and the
    // queue are dropped before the borrowed GPUI window/display can disappear.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    let (globals, mut queue) = registry_queue_init::<Focus>(&connection).ok()?;
    let mut focus = Focus {
        surface: surface.surface.as_ptr() as usize,
        ..Default::default()
    };
    let seat: wl_seat::WlSeat = globals.bind(&queue.handle(), 5..=7, ()).ok()?;
    if queue.roundtrip(&mut focus).is_ok() && focus.keyboard {
        let keyboard = seat.get_keyboard(&queue.handle(), ());
        let _ = queue.roundtrip(&mut focus);
        keyboard.release();
    }
    seat.release();
    let _ = queue.flush();
    Some(focus.right)
}

wayland_client::delegate_noop!(Focus: ignore XdgActivationV1);

/// Forward the portal/launcher token to the actual mapped surface, including
/// activations arriving after the app has started in the background.
pub fn activate(window: &Window, token: String) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use wayland_client::{backend::ObjectId, protocol::wl_surface::WlSurface};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Wayland(surface) = handle.as_raw() else {
        return;
    };
    let Ok(display) = HasDisplayHandle::display_handle(window) else {
        return;
    };
    let RawDisplayHandle::Wayland(wl) = display.as_raw() else {
        return;
    };
    // The proxies below only borrow GPUI's display/surface for this call.
    // Never destroy the foreign surface or read events from GPUI's queue.
    let backend = unsafe { Backend::from_foreign_display(wl.display.as_ptr().cast()) };
    let conn = Connection::from_backend(backend);
    let Ok(id) =
        (unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) })
    else {
        return;
    };
    let Ok(surface) = WlSurface::from_id(&conn, id) else {
        return;
    };
    let Ok((globals, q)) = registry_queue_init::<Focus>(&conn) else {
        return;
    };
    let Ok(activation) = globals.bind::<XdgActivationV1, _, _>(&q.handle(), 1..=1, ()) else {
        return;
    };
    activation.activate(token, &surface);
    activation.destroy();
    let _ = q.flush();
}
