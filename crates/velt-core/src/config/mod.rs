mod credentials;
mod profile;
mod schema;
mod store;

use crate::Result;
use zeroize::Zeroizing;

pub use profile::{Auth, Capabilities, Dialect, Profile, Provider, SearchProvider, Tools};
pub use schema::{ProfileView, SettingsView};
pub use store::Config;

pub type Secret = Zeroizing<String>;

pub trait Vault: Send + Sync + 'static {
    fn get(&self, id: &str) -> Result<Secret>;
    fn put(&self, id: &str, secret: &str) -> Result<()>;
    fn remove(&self, id: &str);
}

pub const DEFAULT_SHORTCUT: &str = "Ctrl+Alt+Space";
pub(super) const FISH_AUDIO_SLOT: &str = "fish-audio";
