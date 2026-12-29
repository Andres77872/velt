//! Shared desktop services. Neither the voice pipeline nor the vault owns a UI.
pub mod audio;
mod audio_io;
#[cfg(target_os = "linux")]
pub mod shortcuts;
pub mod updater;
pub mod vault;

use std::sync::Arc;
use velt_core::audio::VoiceEvent;

/// A 12-byte meter frame, shared by the Tauri IPC adapter and GPUI renderer.
/// Returning false tells the microphone test that its listener has gone away.
pub type LevelSink = Arc<dyn Fn([u8; 12]) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct VoiceHost {
    pub runtime: tokio::runtime::Handle,
    events: Arc<dyn Fn(VoiceEvent) + Send + Sync>,
    tray: Arc<dyn Fn() + Send + Sync>,
}

impl VoiceHost {
    pub fn new(
        runtime: tokio::runtime::Handle,
        events: impl Fn(VoiceEvent) + Send + Sync + 'static,
        tray: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            runtime,
            events: Arc::new(events),
            tray: Arc::new(tray),
        }
    }

    fn emit(&self, event: VoiceEvent) {
        (self.events)(event);
    }

    fn sync_tray(&self) {
        (self.tray)();
    }
}
