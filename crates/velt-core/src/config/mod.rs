mod credentials;
mod profile;
mod schema;
mod store;

use crate::Result;
use zeroize::Zeroizing;

pub use profile::{Auth, Capabilities, Dialect, Profile, Provider, SearchProvider, Tools};
pub use schema::{Appearance, ProfileView, SettingsView, TextSize};
pub use store::Config;

pub type Secret = Zeroizing<String>;

pub trait Vault: Send + Sync + 'static {
    fn get(&self, id: &str) -> Result<Secret>;
    fn put(&self, id: &str, secret: &str) -> Result<()>;
    fn remove(&self, id: &str);
}

/// Global shortcut that shows the panel. `Ctrl` is the Control key on every platform.
pub const DEFAULT_SHORTCUT: &str = "Ctrl+Shift+Space";
/// Opens or focuses the call. An empty preference disables the global binding.
pub const DEFAULT_CALL_SHORTCUT: &str = "Ctrl+Alt+Space";
/// The default before [`SHORTCUT_REVISION`] 1. Settings still holding it move to [`DEFAULT_SHORTCUT`].
pub(super) const LEGACY_DEFAULT_SHORTCUT: &str = "Ctrl+Alt+Space";
/// Bumped when [`DEFAULT_SHORTCUT`] changes, so saved settings move to the new default once and a
/// shortcut chosen afterwards is kept.
pub(super) const SHORTCUT_REVISION: u32 = 1;
pub(super) const FISH_AUDIO_SLOT: &str = "fish-audio";
