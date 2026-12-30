//! GPUI reports Control without the side. Check only the right modifier when
//! our focused panel receives Control and the user selected this binding.
use gpui_kit::Window;

#[cfg(windows)]
pub fn pressed(_: &Window) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_RCONTROL};
    unsafe { GetKeyState(VK_RCONTROL.0 as i32) < 0 }
}

#[cfg(target_os = "macos")]
pub fn pressed(_: &Window) -> bool {
    // Device-dependent AppKit modifier flags, from IOKit/hidsystem/IOLLEvent.h.
    const NX_DEVICERCTLKEYMASK: usize = 0x0000_2000;
    objc2_app_kit::NSEvent::modifierFlags_class().bits() & NX_DEVICERCTLKEYMASK != 0
}

#[cfg(target_os = "linux")]
pub fn pressed(window: &Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    match handle.as_raw() {
        RawWindowHandle::Wayland(surface) => {
            crate::wayland::right_ctrl_pressed(window, surface).unwrap_or(false)
        }
        RawWindowHandle::Xcb(_) => x11_pressed().unwrap_or(false),
        _ => false,
    }
}

#[cfg(target_os = "linux")]
fn x11_pressed() -> Option<bool> {
    use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
    const CONTROL_R: u32 = 0xffe4;
    let (x, _) = x11rb::connect(None).ok()?;
    let first = x.setup().min_keycode;
    let count = x.setup().max_keycode.checked_sub(first)?.checked_add(1)?;
    let map = x.get_keyboard_mapping(first, count).ok()?.reply().ok()?;
    let index = map
        .keysyms
        .chunks(usize::from(map.keysyms_per_keycode.max(1)))
        .position(|keys| keys.contains(&CONTROL_R))?
        + usize::from(first);
    let state = x.query_keymap().ok()?.reply().ok()?;
    Some(state.keys[index / 8] & (1 << (index % 8)) != 0)
}
