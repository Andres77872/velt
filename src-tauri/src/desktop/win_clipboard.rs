use super::{ClipboardImage, ClipboardProbe};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::OnceLock,
    thread,
    time::Duration,
};
use velt_core::attachments::{MAX_IMPORT_BYTES, is_image_path};
use windows::{
    Win32::{
        Foundation::HGLOBAL,
        System::{
            DataExchange::{
                CloseClipboard, GetClipboardData, GetClipboardSequenceNumber,
                IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
            },
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_BITMAP, CF_DIB, CF_DIBV5, CF_HDROP, CF_TEXT, CF_UNICODETEXT},
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
    core::PCWSTR,
};

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const PNG_FORMAT_NAME: [u16; 4] = [b'P' as u16, b'N' as u16, b'G' as u16, 0];
const OPEN_ATTEMPTS: usize = 5;
const OPEN_RETRY_DELAY: Duration = Duration::from_millis(10);
const MAX_HDROP_SCAN: u32 = 64;

fn png_format_id() -> u32 {
    static FORMAT: OnceLock<u32> = OnceLock::new();
    *FORMAT.get_or_init(|| unsafe {
        RegisterClipboardFormatW(PCWSTR(PNG_FORMAT_NAME.as_ptr()))
    })
}

fn format_available(format: u32) -> bool {
    format != 0 && unsafe { IsClipboardFormatAvailable(format).is_ok() }
}

/// Checks only the clipboard's format list and sequence counter without calling `OpenClipboard`,
/// so polling never contends with other Windows apps or clipboard history managers.
pub fn probe() -> ClipboardProbe {
    let change = u64::from(unsafe { GetClipboardSequenceNumber() });
    let png_fmt = png_format_id();
    let image = format_available(u32::from(CF_DIB.0))
        || format_available(u32::from(CF_DIBV5.0))
        || format_available(u32::from(CF_BITMAP.0))
        || format_available(png_fmt);
    let text = format_available(u32::from(CF_UNICODETEXT.0))
        || format_available(u32::from(CF_TEXT.0));
    ClipboardProbe {
        image,
        text,
        change,
    }
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Option<Self> {
        for attempt in 0..OPEN_ATTEMPTS {
            if unsafe { OpenClipboard(None).is_ok() } {
                return Some(Self);
            }
            if attempt + 1 < OPEN_ATTEMPTS {
                thread::sleep(OPEN_RETRY_DELAY);
            }
        }
        None
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn read_png_clipboard() -> Option<Vec<u8>> {
    let format = png_format_id();
    if !format_available(format) {
        return None;
    }
    let handle = unsafe { GetClipboardData(format).ok()? };
    if handle.0.is_null() {
        return None;
    }
    let hglobal = HGLOBAL(handle.0);
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        return None;
    }
    let size = unsafe { GlobalSize(hglobal) };
    let bytes = if size >= PNG_MAGIC.len() && size <= MAX_IMPORT_BYTES {
        let slice = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) };
        slice.starts_with(&PNG_MAGIC).then(|| slice.to_vec())
    } else {
        None
    };
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    bytes
}

fn read_hdrop_image_file() -> Option<PathBuf> {
    if !format_available(u32::from(CF_HDROP.0)) {
        return None;
    }
    let handle = unsafe { GetClipboardData(u32::from(CF_HDROP.0)).ok()? };
    if handle.0.is_null() {
        return None;
    }
    let hdrop = HDROP(handle.0);
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) }.min(MAX_HDROP_SCAN);
    for index in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, index, None) };
        if len == 0 {
            continue;
        }
        let mut buffer = vec![0u16; (len as usize) + 1];
        let written = unsafe { DragQueryFileW(hdrop, index, Some(&mut buffer)) };
        if written == 0 {
            continue;
        }
        let path = PathBuf::from(OsString::from_wide(&buffer[..written as usize]));
        if is_image_path(&path) {
            return Some(path);
        }
    }
    None
}

/// Fast path before falling back to `arboard` (`CF_DIB`/`CF_DIBV5`): preserves original alpha
/// when the source app offers `"PNG"` (Snipping Tool, browsers) and supports pasting image
/// files copied in File Explorer (`CF_HDROP`).
pub fn read_clipboard_image() -> Option<ClipboardImage> {
    let _guard = ClipboardGuard::open()?;
    if let Some(bytes) = read_png_clipboard() {
        return Some(ClipboardImage::Encoded(bytes));
    }
    if let Some(path) = read_hdrop_image_file() {
        return Some(ClipboardImage::File(path));
    }
    None
}
