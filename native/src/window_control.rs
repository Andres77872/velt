//! Desktop window handles stay on the GPUI main thread with the panel.
use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(windows)]
pub struct WindowControl(windows::Win32::Foundation::HWND);

#[cfg(windows)]
impl WindowControl {
    pub fn open(window: &Window) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        Some(Self(windows::Win32::Foundation::HWND(
            handle.hwnd.get() as *mut _
        )))
    }

    pub fn visible(&self, show: bool) -> anyhow::Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindow};
        // SAFETY: the HWND is owned by the live panel. ShowWindow returns
        // the previous visibility, not a success indicator.
        unsafe {
            let _ = ShowWindow(self.0, if show { SW_SHOW } else { SW_HIDE });
        }
        Ok(())
    }

    pub fn pin(&self, active: bool) -> anyhow::Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        };
        let position = if active { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // SAFETY: the handle belongs to this GPUI panel and only Z order changes.
        unsafe {
            SetWindowPos(
                self.0,
                Some(position),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub struct WindowControl(objc2::rc::Retained<objc2_app_kit::NSWindow>);

#[cfg(target_os = "macos")]
impl WindowControl {
    pub fn open(window: &Window) -> Option<Self> {
        let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        // SAFETY: the AppKit raw window handle is a live NSView on the main
        // thread. Retain its window, never the borrowed view pointer.
        let view = unsafe { handle.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
        Some(Self(view.window()?))
    }

    pub fn visible(&self, show: bool) -> anyhow::Result<()> {
        if show {
            self.0.makeKeyAndOrderFront(None);
        } else {
            self.0.orderOut(None);
        }
        Ok(())
    }

    pub fn pin(&self, active: bool) -> anyhow::Result<()> {
        use objc2_app_kit::{NSFloatingWindowLevel, NSNormalWindowLevel};
        self.0.setLevel(if active {
            NSFloatingWindowLevel
        } else {
            NSNormalWindowLevel
        });
        Ok(())
    }
}
