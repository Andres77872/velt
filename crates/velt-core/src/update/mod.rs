mod client;
mod install;
mod manifest;
#[cfg(test)]
mod tests;
mod version;

pub use client::{DownloadCancel, DownloadOutcome, UpdateClient};
pub use install::{
    install_appimage_bytes, install_gpui_bytes, install_quick_archive_bytes, is_dir_writable,
};
pub use manifest::{
    asset_download_url, checksums_filename, parse_checksum, parse_latest_manifest,
    parse_tag_from_release_url, release_tag_url, sha256_hex, truncate_notes, validate_download_url,
    validate_release_url, verify_sha256,
};
pub use version::{SemVer, is_check_due, is_update_available, normalize_version};

use crate::locale::Message;
use serde::{Deserialize, Serialize};

pub const REPO_OWNER: &str = "Andres77872";
pub const REPO_NAME: &str = "velt";
pub const LATEST_MANIFEST_URL: &str =
    "https://github.com/Andres77872/velt/releases/latest/download/latest.json";
pub const LATEST_RELEASE_URL: &str = "https://github.com/Andres77872/velt/releases/latest";
pub const INSTALL_COMMAND: &str =
    "curl -sSL https://raw.githubusercontent.com/Andres77872/velt/master/scripts/install.sh | bash";
pub const INSTALL_COMMAND_WINDOWS: &str =
    "irm https://raw.githubusercontent.com/Andres77872/velt/master/scripts/install.ps1 | iex";

pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const MAX_CHECKSUMS_BYTES: usize = 64 * 1024;
pub const MAX_NOTES_BYTES: usize = 16 * 1024;
pub const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    pub auto_check: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<u64>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto_check: true,
            skipped_version: None,
            last_checked_at: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallKind {
    LinuxAppImage,
    LinuxDeb,
    LinuxQuickInstall,
    LinuxPortable,
    MacOsApp,
    WindowsNsis,
    WindowsQuickInstall,
    WindowsZip,
    WindowsPortable,
    Development,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateCapability {
    SelfUpdate,
    NotifyOnly,
    DevDisabled,
}

#[derive(Clone, Debug, Serialize)]
pub struct AvailableUpdate {
    pub version: String,
    pub pub_date: Option<String>,
    pub notes: String,
    pub release_url: String,
    pub skipped: bool,
    pub manual_command: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available {
        update: AvailableUpdate,
    },
    Downloading {
        update: AvailableUpdate,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    Installing {
        update: AvailableUpdate,
    },
    ReadyToRestart {
        update: AvailableUpdate,
    },
    Error {
        message: Message,
        retryable: bool,
        fallback_update: Option<AvailableUpdate>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct UpdateSnapshot {
    pub current_version: String,
    pub install_kind: InstallKind,
    pub capability: UpdateCapability,
    pub capability_reason: Option<Message>,
    pub last_checked_at: Option<u64>,
    pub state: UpdateStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseManifest {
    pub version: SemVer,
    pub pub_date: Option<String>,
    pub notes: String,
    pub release_url: String,
    pub velt_assets: std::collections::BTreeMap<String, Vec<String>>,
    pub gpui_assets: std::collections::BTreeMap<String, Vec<String>>,
}
