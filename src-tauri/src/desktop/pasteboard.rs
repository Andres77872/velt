use super::ClipboardProbe;
use objc2::{
    ClassType, msg_send,
    rc::{Retained, autoreleasepool},
};
use objc2_app_kit::NSPasteboard;

const IMAGE_TYPES: [&str; 4] = ["public.png", "public.tiff", "public.jpeg", "public.heic"];
const TEXT_TYPE: &str = "public.utf8-plain-text";

/// Reads only the general pasteboard's type list and change count, never its data, so macOS
/// does not treat this as a pasteboard read.
// Some of these methods are marked safe in newer objc2-app-kit releases.
#[allow(unused_unsafe)]
pub fn probe() -> ClipboardProbe {
    autoreleasepool(|_| {
        // `generalPasteboard` can return nil (for example outside a login session), so take
        // it as an Option instead of letting objc2 panic.
        let pasteboard: Option<Retained<NSPasteboard>> =
            unsafe { msg_send![NSPasteboard::class(), generalPasteboard] };
        let Some(pasteboard) = pasteboard else {
            return ClipboardProbe::default();
        };
        let mut probe = ClipboardProbe {
            change: unsafe { pasteboard.changeCount() }.max(0) as u64,
            ..ClipboardProbe::default()
        };
        if let Some(types) = unsafe { pasteboard.types() } {
            for kind in types.iter() {
                let kind = kind.to_string();
                probe.image |= IMAGE_TYPES.contains(&kind.as_str());
                probe.text |= kind == TEXT_TYPE;
            }
        }
        probe
    })
}
