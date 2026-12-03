use crate::{Error, Result, locale::Message};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    fmt, fs,
    io::Write,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use url::Url;

pub const REPO_OWNER: &str = "Andres77872";
pub const REPO_NAME: &str = "velt";
pub const LATEST_MANIFEST_URL: &str =
    "https://github.com/Andres77872/velt/releases/latest/download/latest.json";
pub const LATEST_RELEASE_URL: &str = "https://github.com/Andres77872/velt/releases/latest";
pub const INSTALL_COMMAND: &str =
    "curl -sSL https://raw.githubusercontent.com/Andres77872/velt/master/scripts/install.sh | bash";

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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let (without_build, build) = match without_v.split_once('+') {
            Some((left, right)) => (left, Some(right)),
            None => (without_v, None),
        };
        if let Some(build) = build
            && (build.is_empty()
                || build.split('.').any(|part| {
                    part.is_empty()
                        || !part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
        {
            return None;
        }
        let (core, pre) = match without_build.split_once('-') {
            Some((left, right)) => (left, Some(right)),
            None => (without_build, None),
        };
        if let Some(pre) = pre
            && (pre.is_empty()
                || pre.split('.').any(|part| {
                    part.is_empty()
                        || !part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
        {
            return None;
        }
        let mut parts = core.split('.');
        let major = parse_numeric_part(parts.next()?)?;
        let minor = parse_numeric_part(parts.next()?)?;
        let patch = parse_numeric_part(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            pre: pre.map(str::to_owned),
        })
    }

    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| compare_prerelease(self.pre.as_deref(), other.pre.as_deref()))
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(left: Option<&str>, right: Option<&str>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => {
            let mut a_parts = a.split('.');
            let mut b_parts = b.split('.');
            loop {
                match (a_parts.next(), b_parts.next()) {
                    (None, None) => return Ordering::Equal,
                    (None, Some(_)) => return Ordering::Less,
                    (Some(_), None) => return Ordering::Greater,
                    (Some(x), Some(y)) if x == y => continue,
                    (Some(x), Some(y)) => {
                        let x_num = parse_numeric_part(x);
                        let y_num = parse_numeric_part(y);
                        return match (x_num, y_num) {
                            (Some(xn), Some(yn)) => xn.cmp(&yn),
                            (Some(_), None) => Ordering::Less,
                            (None, Some(_)) => Ordering::Greater,
                            (None, None) => x.cmp(y),
                        };
                    }
                }
            }
        }
    }
}

pub fn normalize_version(raw: &str) -> Option<String> {
    SemVer::parse(raw).map(|v| v.to_string())
}

/// Stable-channel comparison: only returns `true` when `remote` is a non-prerelease
/// version strictly greater than `current`. Never allows downgrades.
pub fn is_update_available(current: &str, remote: &str) -> bool {
    let (Some(current), Some(remote)) = (SemVer::parse(current), SemVer::parse(remote)) else {
        return false;
    };
    !remote.is_prerelease() && remote > current
}

pub fn is_check_due(last_checked_at: Option<u64>, now_epoch: u64, interval_secs: u64) -> bool {
    let Some(last) = last_checked_at else {
        return true;
    };
    if last > now_epoch {
        return true;
    }
    now_epoch - last >= interval_secs
}

pub fn release_tag_url(version: &str) -> Option<String> {
    let ver = SemVer::parse(version)?;
    Some(format!(
        "https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/tag/v{ver}"
    ))
}

pub fn asset_download_url(version: &str, filename: &str) -> Option<String> {
    let ver = SemVer::parse(version)?;
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
        || filename.bytes().any(|b| b <= 0x20 || b == 0x7f)
    {
        return None;
    }
    Some(format!(
        "https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/download/v{ver}/{filename}"
    ))
}

pub fn checksums_filename(version: &str) -> Option<String> {
    let ver = SemVer::parse(version)?;
    Some(format!("velt_{ver}_checksums.txt"))
}

pub fn validate_release_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw.trim()).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if url.host_str() != Some("github.com") {
        return None;
    }
    let expected_prefix = format!("/{REPO_OWNER}/{REPO_NAME}/releases/");
    if !url.path().starts_with(&expected_prefix) {
        return None;
    }
    Some(url)
}

pub fn validate_download_url(raw: &str, allow_local_http: bool) -> Option<Url> {
    let url = Url::parse(raw.trim()).ok()?;
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if allow_local_http
        && url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
    {
        return Some(url);
    }
    if url.scheme() != "https" {
        return None;
    }
    match url.host_str() {
        Some("github.com") => {
            let dl_prefix = format!("/{REPO_OWNER}/{REPO_NAME}/releases/download/");
            let latest_prefix = format!("/{REPO_OWNER}/{REPO_NAME}/releases/latest/download/");
            if url.path().starts_with(&dl_prefix) || url.path().starts_with(&latest_prefix) {
                Some(url)
            } else {
                None
            }
        }
        Some("objects.githubusercontent.com" | "release-assets.githubusercontent.com") => Some(url),
        _ => None,
    }
}

pub fn parse_tag_from_release_url(raw: &str) -> Option<SemVer> {
    let url = validate_release_url(raw)?;
    let prefix = format!("/{REPO_OWNER}/{REPO_NAME}/releases/tag/");
    let tail = url.path().strip_prefix(&prefix)?;
    let tag = tail.split('/').next()?;
    SemVer::parse(tag)
}

#[derive(Deserialize)]
struct RawLatestManifest {
    version: String,
    #[serde(default)]
    pub_date: Option<String>,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    release_url: Option<String>,
}

pub fn parse_latest_manifest(bytes: &[u8]) -> Option<ReleaseManifest> {
    if bytes.is_empty() || bytes.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    let raw: RawLatestManifest = serde_json::from_slice(bytes).ok()?;
    let version = SemVer::parse(&raw.version)?;
    let default_url = release_tag_url(&version.to_string())?;
    let release_url = raw
        .release_url
        .as_deref()
        .and_then(validate_release_url)
        .map(|u| u.to_string())
        .unwrap_or(default_url);
    let pub_date = raw
        .pub_date
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && s.len() <= 64);
    Some(ReleaseManifest {
        version,
        pub_date,
        notes: truncate_notes(&raw.notes, MAX_NOTES_BYTES),
        release_url,
    })
}

pub fn truncate_notes(raw: &str, max_bytes: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_owned();
    }
    const ELLIPSIS: &str = "…";
    if max_bytes <= ELLIPSIS.len() {
        return String::new();
    }
    let mut end = max_bytes - ELLIPSIS.len();
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = trimmed[..end].trim_end().to_owned();
    out.push_str(ELLIPSIS);
    out
}

pub fn parse_checksum(checksums_text: &str, asset_name: &str) -> Option<String> {
    for line in checksums_text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let cleaned = name
            .strip_prefix('*')
            .or_else(|| name.strip_prefix("./"))
            .unwrap_or(name);
        if cleaned == asset_name
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> bool {
    expected_hex.len() == 64
        && expected_hex.bytes().all(|b| b.is_ascii_hexdigit())
        && sha256_hex(bytes).eq_ignore_ascii_case(expected_hex)
}

#[derive(Clone, Default)]
pub struct DownloadCancel(CancellationToken);

impl DownloadCancel {
    pub fn new() -> Self {
        Self(CancellationToken::new())
    }

    pub fn cancel(&self) {
        self.0.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }
}

pub enum DownloadOutcome {
    Complete(Vec<u8>),
    Cancelled,
}

pub struct UpdateClient {
    http: reqwest::Client,
    allow_local_http: bool,
}

impl UpdateClient {
    pub fn new(app_version: &str, allow_local_http: bool) -> Result<Self> {
        let user_agent = format!("Velt/{app_version}");
        let redirect = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 8 {
                return attempt.error("too many redirects");
            }
            let target = attempt.url().as_str();
            if validate_download_url(target, allow_local_http).is_some()
                || validate_release_url(target).is_some()
            {
                attempt.follow()
            } else {
                attempt.error("untrusted redirect target")
            }
        });
        let http = reqwest::Client::builder()
            .user_agent(user_agent)
            .connect_timeout(Duration::from_secs(10))
            .redirect(redirect)
            .build()
            .map_err(|_| Error::message("error.update_check"))?;
        Ok(Self {
            http,
            allow_local_http,
        })
    }

    pub async fn fetch_latest(&self, endpoint_override: Option<&str>) -> Result<ReleaseManifest> {
        let url = endpoint_override.unwrap_or(LATEST_MANIFEST_URL);
        if validate_download_url(url, self.allow_local_http).is_none() {
            return Err(Error::message("error.update_check"));
        }

        let response = tokio::time::timeout(
            Duration::from_secs(15),
            self.http
                .get(url)
                .header(reqwest::header::ACCEPT, "application/json")
                .send(),
        )
        .await
        .map_err(|_| Error::message("error.update_check"))?
        .map_err(|_| Error::message("error.update_check"))?;

        if response.status().is_success() {
            let bytes = read_bounded(response, MAX_MANIFEST_BYTES, Duration::from_secs(15))
                .await
                .map_err(|_| Error::message("error.update_check"))?;
            return parse_latest_manifest(&bytes)
                .ok_or_else(|| Error::message("error.update_check"));
        }

        if endpoint_override.is_none() && response.status() == reqwest::StatusCode::NOT_FOUND {
            return self.fetch_latest_from_redirect().await;
        }

        Err(Error::message("error.update_check"))
    }

    async fn fetch_latest_from_redirect(&self) -> Result<ReleaseManifest> {
        let response = tokio::time::timeout(
            Duration::from_secs(15),
            self.http.head(LATEST_RELEASE_URL).send(),
        )
        .await
        .map_err(|_| Error::message("error.update_check"))?
        .map_err(|_| Error::message("error.update_check"))?;

        if !response.status().is_success() {
            return Err(Error::message("error.update_check"));
        }
        let final_url = response.url().as_str();
        let version = parse_tag_from_release_url(final_url)
            .ok_or_else(|| Error::message("error.update_check"))?;
        let release_url = release_tag_url(&version.to_string())
            .ok_or_else(|| Error::message("error.update_check"))?;
        Ok(ReleaseManifest {
            version,
            pub_date: None,
            notes: String::new(),
            release_url,
        })
    }

    pub async fn fetch_checksum(&self, checksums_url: &str, asset_name: &str) -> Result<String> {
        if validate_download_url(checksums_url, self.allow_local_http).is_none() {
            return Err(Error::message("error.update_download"));
        }
        let response = tokio::time::timeout(
            Duration::from_secs(15),
            self.http.get(checksums_url).send(),
        )
        .await
        .map_err(|_| Error::message("error.update_download"))?
        .map_err(|_| Error::message("error.update_download"))?;

        if !response.status().is_success() {
            return Err(Error::message("error.update_download"));
        }
        let bytes = read_bounded(response, MAX_CHECKSUMS_BYTES, Duration::from_secs(15))
            .await
            .map_err(|_| Error::message("error.update_download"))?;
        let text = String::from_utf8(bytes).map_err(|_| Error::message("error.update_signature"))?;
        parse_checksum(&text, asset_name).ok_or_else(|| Error::message("error.update_signature"))
    }

    pub async fn download_verified<F>(
        &self,
        url: &str,
        expected_sha256: &str,
        cancel: DownloadCancel,
        mut on_progress: F,
    ) -> Result<DownloadOutcome>
    where
        F: FnMut(u64, Option<u64>),
    {
        if validate_download_url(url, self.allow_local_http).is_none() {
            return Err(Error::message("error.update_download"));
        }
        if expected_sha256.len() != 64 || !expected_sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::message("error.update_signature"));
        }

        let response = tokio::select! {
            _ = cancel.0.cancelled() => return Ok(DownloadOutcome::Cancelled),
            res = tokio::time::timeout(Duration::from_secs(30), self.http.get(url).send()) => {
                res.map_err(|_| Error::message("error.update_download"))?
                    .map_err(|_| Error::message("error.update_download"))?
            }
        };

        if !response.status().is_success() {
            return Err(Error::message("error.update_download"));
        }

        let total = response.content_length();
        if total.is_some_and(|len| len > MAX_DOWNLOAD_BYTES) {
            return Err(Error::message("error.update_download"));
        }

        let mut stream = response.bytes_stream();
        let mut payload = Vec::with_capacity(
            total
                .map(|n| n.min(4 * 1024 * 1024) as usize)
                .unwrap_or(64 * 1024),
        );
        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut last_emit = Instant::now();
        let mut last_percent: Option<u64> = None;

        on_progress(0, total);

        loop {
            let chunk = tokio::select! {
                _ = cancel.0.cancelled() => return Ok(DownloadOutcome::Cancelled),
                next = tokio::time::timeout(Duration::from_secs(30), stream.next()) => {
                    match next {
                        Ok(Some(Ok(bytes))) => bytes,
                        Ok(Some(Err(_))) | Err(_) => {
                            return Err(Error::message("error.update_download"));
                        }
                        Ok(None) => break,
                    }
                }
            };

            downloaded = downloaded
                .checked_add(chunk.len() as u64)
                .ok_or_else(|| Error::message("error.update_download"))?;
            if downloaded > MAX_DOWNLOAD_BYTES {
                return Err(Error::message("error.update_download"));
            }
            hasher.update(&chunk);
            payload.extend_from_slice(&chunk);

            let percent = total
                .filter(|&t| t > 0)
                .map(|t| downloaded.saturating_mul(100) / t);
            let percent_changed = match (percent, last_percent) {
                (Some(cur), Some(prev)) => cur >= prev + 2,
                (Some(_), None) => true,
                _ => false,
            };
            if last_emit.elapsed() >= Duration::from_millis(100) || percent_changed {
                on_progress(downloaded, total);
                last_emit = Instant::now();
                last_percent = percent;
            }
        }

        if payload.is_empty() {
            return Err(Error::message("error.update_download"));
        }

        on_progress(downloaded, total);

        let digest = hasher.finalize();
        let mut actual = String::with_capacity(64);
        for byte in digest {
            use fmt::Write;
            let _ = write!(&mut actual, "{byte:02x}");
        }
        if !actual.eq_ignore_ascii_case(expected_sha256) {
            return Err(Error::message("error.update_signature"));
        }

        Ok(DownloadOutcome::Complete(payload))
    }
}

async fn read_bounded(
    response: reqwest::Response,
    max_bytes: usize,
    timeout: Duration,
) -> std::result::Result<Vec<u8>, ()> {
    if response
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        return Err(());
    }
    let mut stream = response.bytes_stream();
    let mut out = Vec::new();
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(());
        }
        match tokio::time::timeout(remaining, stream.next()).await {
            Ok(Some(Ok(chunk))) => {
                if out.len().saturating_add(chunk.len()) > max_bytes {
                    return Err(());
                }
                out.extend_from_slice(&chunk);
            }
            Ok(Some(Err(_))) | Err(_) => return Err(()),
            Ok(None) => return Ok(out),
        }
    }
}

pub fn is_dir_writable(dir: &Path) -> bool {
    tempfile::NamedTempFile::new_in(dir).is_ok()
}

pub fn install_appimage_bytes(target_path: &Path, bytes: &[u8]) -> Result<()> {
    let meta = fs::symlink_metadata(target_path)
        .map_err(|_| Error::message("error.update_install"))?;
    if !meta.file_type().is_file() {
        return Err(Error::message("error.update_install"));
    }
    let parent = target_path
        .parent()
        .ok_or_else(|| Error::message("error.update_install"))?;
    atomic_replace_executable(parent, target_path, bytes)
}

pub fn install_quick_archive_bytes(
    target_binary: &Path,
    xdg_data_home: &Path,
    version: &str,
    archive_bytes: &[u8],
) -> Result<()> {
    let bin_dir = target_binary
        .parent()
        .ok_or_else(|| Error::message("error.update_install"))?;
    if let Ok(meta) = fs::symlink_metadata(target_binary)
        && !meta.file_type().is_file()
    {
        return Err(Error::message("error.update_install"));
    }

    let work = tempfile::tempdir().map_err(|_| Error::message("error.update_install"))?;
    let archive_path = work.path().join("velt.tar.gz");
    fs::write(&archive_path, archive_bytes).map_err(|_| Error::message("error.update_install"))?;

    // Inspect archive entries before extracting to reject path traversal.
    let listing = Command::new("tar")
        .arg("-tzf")
        .arg(&archive_path)
        .output()
        .map_err(|_| Error::message("error.update_install"))?;
    if !listing.status.success() {
        return Err(Error::message("error.update_install"));
    }
    let list_text =
        String::from_utf8(listing.stdout).map_err(|_| Error::message("error.update_install"))?;
    for entry in list_text.lines() {
        if entry.starts_with('/')
            || entry.split('/').any(|segment| segment == "..")
        {
            return Err(Error::message("error.update_install"));
        }
    }

    let extract_dir = work.path().join("extract");
    fs::create_dir(&extract_dir).map_err(|_| Error::message("error.update_install"))?;
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(&archive_path)
        .arg("-C")
        .arg(&extract_dir)
        .status()
        .map_err(|_| Error::message("error.update_install"))?;
    if !status.success() {
        return Err(Error::message("error.update_install"));
    }

    let extracted_bin = find_extracted_binary(&extract_dir)
        .ok_or_else(|| Error::message("error.update_install"))?;
    let bin_bytes = fs::read(&extracted_bin).map_err(|_| Error::message("error.update_install"))?;
    if bin_bytes.is_empty() {
        return Err(Error::message("error.update_install"));
    }

    atomic_replace_executable(bin_dir, target_binary, &bin_bytes)?;

    // Keep install.sh version stamp and Linux desktop assets in sync (best effort).
    let bin_hash = sha256_hex(&bin_bytes);
    let stamp_dir = xdg_data_home.join("io.velt.desktop");
    if fs::create_dir_all(&stamp_dir).is_ok()
        && let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&stamp_dir)
        && writeln!(tmp, "{version} {bin_hash}").is_ok()
    {
        let _ = tmp.persist(stamp_dir.join(".installed-version"));
    }

    if let Some(stage_root) = extracted_bin.parent() {
        sync_linux_desktop_assets(stage_root, target_binary, xdg_data_home);
    }

    Ok(())
}

fn find_extracted_binary(extract_dir: &Path) -> Option<std::path::PathBuf> {
    let direct = extract_dir.join("velt");
    if fs::symlink_metadata(&direct)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
    {
        return Some(direct);
    }
    for entry in fs::read_dir(extract_dir).ok()?.flatten() {
        let candidate = entry.path().join("velt");
        if fs::symlink_metadata(&candidate)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
        {
            return Some(candidate);
        }
    }
    None
}

fn sync_linux_desktop_assets(stage_root: &Path, target_binary: &Path, xdg_data_home: &Path) {
    let desktop_src = stage_root.join("io.velt.desktop.desktop");
    if fs::symlink_metadata(&desktop_src)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
        && let Ok(raw) = fs::read_to_string(&desktop_src)
    {
        let apps_dir = xdg_data_home.join("applications");
        if fs::create_dir_all(&apps_dir).is_ok() {
            let exec_path = target_binary.display().to_string();
            let exec_line = if exec_path
                .chars()
                .any(|c| c.is_whitespace() || c == '"' || c == '\'' || c == '\\')
            {
                let escaped = exec_path.replace('\\', "\\\\").replace('"', "\\\"");
                format!("Exec=\"{escaped}\" --show")
            } else {
                format!("Exec={exec_path} --show")
            };
            let mut rendered = String::with_capacity(raw.len() + exec_line.len());
            for line in raw.lines() {
                if line.starts_with("Exec=") {
                    rendered.push_str(&exec_line);
                } else {
                    rendered.push_str(line);
                }
                rendered.push('\n');
            }
            if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&apps_dir)
                && tmp.write_all(rendered.as_bytes()).is_ok()
            {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = tmp
                        .as_file()
                        .set_permissions(fs::Permissions::from_mode(0o644));
                }
                let _ = tmp.persist(apps_dir.join("io.velt.desktop.desktop"));
            }
        }
    }

    let svg_src = stage_root.join("velt.svg");
    if fs::symlink_metadata(&svg_src)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
    {
        let dst_dir = xdg_data_home.join("icons/hicolor/scalable/apps");
        if fs::create_dir_all(&dst_dir).is_ok() {
            let _ = fs::copy(&svg_src, dst_dir.join("velt.svg"));
        }
    }

    let png_src = stage_root.join("velt.png");
    if fs::symlink_metadata(&png_src)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
    {
        let dst_dir = xdg_data_home.join("icons/hicolor/128x128/apps");
        if fs::create_dir_all(&dst_dir).is_ok() {
            let _ = fs::copy(&png_src, dst_dir.join("velt.png"));
        }
    }
}

fn atomic_replace_executable(parent: &Path, target: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(parent).map_err(|_| Error::message("error.update_install"))?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| Error::message("error.update_install"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))
            .map_err(|_| Error::message("error.update_install"))?;
    }
    tmp.persist(target)
        .map_err(|_| Error::message("error.update_install"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_ordering_and_stable_channel_policy() {
        assert!(is_update_available("0.1.1", "0.1.2"));
        assert!(is_update_available("v0.1.9", "v0.1.10"));
        assert!(is_update_available("0.1.1", "0.2.0"));
        assert!(is_update_available("0.1.1-rc.1", "0.1.1"));
        assert!(!is_update_available("0.1.1", "0.1.1"));
        assert!(!is_update_available("0.1.2", "0.1.1"));
        assert!(!is_update_available("0.1.1", "0.1.2-beta.1"));
        assert!(!is_update_available("0.1.1", "not-a-version"));
        assert_eq!(SemVer::parse("v0.1.1+abc").unwrap().to_string(), "0.1.1");
        assert!(SemVer::parse("0.1.2-rc.10") > SemVer::parse("0.1.2-rc.2"));
    }

    #[test]
    fn cooldown_handles_missing_due_and_clock_skew() {
        assert!(is_check_due(None, 1000, CHECK_INTERVAL_SECS));
        assert!(!is_check_due(Some(1000), 1000 + 3600, CHECK_INTERVAL_SECS));
        assert!(is_check_due(
            Some(1000),
            1000 + CHECK_INTERVAL_SECS,
            CHECK_INTERVAL_SECS
        ));
        assert!(is_check_due(Some(5000), 1000, CHECK_INTERVAL_SECS));
    }

    #[test]
    fn url_allowlist_blocks_untrusted_hosts_and_http() {
        assert!(
            validate_release_url("https://github.com/Andres77872/velt/releases/tag/v0.1.2")
                .is_some()
        );
        assert!(
            validate_release_url("http://github.com/Andres77872/velt/releases/tag/v0.1.2")
                .is_none()
        );
        assert!(
            validate_release_url("https://github.com/attacker/velt/releases/tag/v0.1.2").is_none()
        );
        assert!(
            validate_download_url(
                "https://github.com/Andres77872/velt/releases/download/v0.1.2/velt_0.1.2_linux_amd64.tar.gz",
                false
            )
            .is_some()
        );
        assert!(
            validate_download_url(
                "https://objects.githubusercontent.com/github-production-release-asset/123",
                false
            )
            .is_some()
        );
        assert!(validate_download_url("https://evil.example/velt.AppImage", false).is_none());
        assert!(validate_download_url("http://127.0.0.1:8787/latest.json", false).is_none());
        assert!(validate_download_url("http://127.0.0.1:8787/latest.json", true).is_some());
        assert_eq!(
            parse_tag_from_release_url("https://github.com/Andres77872/velt/releases/tag/v0.1.2")
                .unwrap()
                .to_string(),
            "0.1.2"
        );
    }

    #[test]
    fn checksums_and_notes_truncation_are_safe() {
        let data = b"hello velt";
        let hash = sha256_hex(data);
        let text = format!(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  other.tar.gz\n{hash}  velt_0.1.2_linux_amd64.tar.gz\n"
        );
        let parsed = parse_checksum(&text, "velt_0.1.2_linux_amd64.tar.gz").unwrap();
        assert_eq!(parsed, hash);
        assert!(verify_sha256(data, &parsed));
        assert!(!verify_sha256(b"tampered", &parsed));

        let multi = "Actualización rápida — 🚀".repeat(20);
        let truncated = truncate_notes(&multi, 32);
        assert!(truncated.len() <= 32);
        assert!(truncated.ends_with('…'));
    }

    #[test]
    fn manifest_parsing_sanitizes_release_url_and_caps_size() {
        let body = br#"{
            "version": "v0.1.2",
            "pub_date": "2026-12-03T12:00:00Z",
            "notes": "- Bug fixes",
            "release_url": "https://evil.example/phish"
        }"#;
        let manifest = parse_latest_manifest(body).unwrap();
        assert_eq!(manifest.version.to_string(), "0.1.2");
        assert_eq!(
            manifest.release_url,
            "https://github.com/Andres77872/velt/releases/tag/v0.1.2"
        );
        assert!(parse_latest_manifest(&vec![b' '; MAX_MANIFEST_BYTES + 1]).is_none());
    }

    #[test]
    fn atomic_appimage_and_quick_archive_install_work_safely() {
        let root = tempfile::tempdir().unwrap();
        let appimage = root.path().join("Velt.AppImage");
        fs::write(&appimage, b"old-appimage").unwrap();
        install_appimage_bytes(&appimage, b"new-appimage").unwrap();
        assert_eq!(fs::read(&appimage).unwrap(), b"new-appimage");

        #[cfg(unix)]
        {
            let link = root.path().join("linked.AppImage");
            std::os::unix::fs::symlink(&appimage, &link).unwrap();
            assert!(install_appimage_bytes(&link, b"nope").is_err());
        }

        let stage = root.path().join("stage");
        let pkg = stage.join("velt_0.1.2_linux_amd64");
        fs::create_dir_all(&pkg).unwrap();
        fs::write(pkg.join("velt"), b"new-velt-binary").unwrap();
        fs::write(
            pkg.join("io.velt.desktop.desktop"),
            "[Desktop Entry]\nName=Velt\nExec=velt --show\n",
        )
        .unwrap();
        fs::write(pkg.join("velt.svg"), b"<svg/>").unwrap();
        let archive = root.path().join("velt_0.1.2_linux_amd64.tar.gz");
        let status = Command::new("tar")
            .arg("-C")
            .arg(&stage)
            .arg("-czf")
            .arg(&archive)
            .arg("velt_0.1.2_linux_amd64")
            .status()
            .unwrap();
        assert!(status.success());

        let bin_dir = root.path().join("bin");
        let data_home = root.path().join("share");
        fs::create_dir_all(&bin_dir).unwrap();
        let target_bin = bin_dir.join("velt");
        fs::write(&target_bin, b"old-velt-binary").unwrap();

        install_quick_archive_bytes(&target_bin, &data_home, "0.1.2", &fs::read(&archive).unwrap())
            .unwrap();
        assert_eq!(fs::read(&target_bin).unwrap(), b"new-velt-binary");
        let stamp = fs::read_to_string(data_home.join("io.velt.desktop/.installed-version")).unwrap();
        assert!(stamp.starts_with("0.1.2 "));
        assert!(stamp.contains(&sha256_hex(b"new-velt-binary")));
        let desktop = fs::read_to_string(data_home.join("applications/io.velt.desktop.desktop")).unwrap();
        assert!(desktop.contains(&format!("Exec={} --show", target_bin.display())));
        assert_eq!(
            fs::read(data_home.join("icons/hicolor/scalable/apps/velt.svg")).unwrap(),
            b"<svg/>"
        );
    }

    #[tokio::test]
    async fn update_client_fetches_manifest_verifies_checksum_and_supports_cancel() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };

        let payload = b"synthetic-velt-release-payload-bytes".to_vec();
        let good_hash = sha256_hex(&payload);
        let checksums = format!("{good_hash}  velt_0.1.2_linux_amd64.tar.gz\n");
        let manifest = r#"{"version":"0.1.2","pub_date":"2026-12-03T12:00:00Z","notes":"- Added updates"}"#;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let payload_srv = payload.clone();
        let checksums_srv = checksums.clone();

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut req = [0u8; 1024];
                let n = socket.read(&mut req).await.unwrap_or(0);
                let first_line = String::from_utf8_lossy(&req[..n])
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned();
                let (content_type, body): (&str, Vec<u8>) = if first_line.contains("/latest.json") {
                    ("application/json", manifest.as_bytes().to_vec())
                } else if first_line.contains("/checksums.txt") {
                    ("text/plain", checksums_srv.as_bytes().to_vec())
                } else if first_line.contains("/asset.tar.gz") {
                    ("application/octet-stream", payload_srv.clone())
                } else {
                    ("text/plain", b"not found".to_vec())
                };
                let status = if first_line.contains("/latest.json")
                    || first_line.contains("/checksums.txt")
                    || first_line.contains("/asset.tar.gz")
                {
                    "200 OK"
                } else {
                    "404 Not Found"
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(&body).await;
            }
        });

        let base = format!("http://{addr}");
        let client = UpdateClient::new("0.1.1", true).unwrap();

        let fetched = client
            .fetch_latest(Some(&format!("{base}/latest.json")))
            .await
            .unwrap();
        assert_eq!(fetched.version.to_string(), "0.1.2");
        assert_eq!(fetched.notes, "- Added updates");

        let parsed_hash = client
            .fetch_checksum(&format!("{base}/checksums.txt"), "velt_0.1.2_linux_amd64.tar.gz")
            .await
            .unwrap();
        assert_eq!(parsed_hash, good_hash);

        let mut progress_seen = false;
        let outcome = client
            .download_verified(
                &format!("{base}/asset.tar.gz"),
                &parsed_hash,
                DownloadCancel::new(),
                |done, total| {
                    if done > 0 && total == Some(payload.len() as u64) {
                        progress_seen = true;
                    }
                },
            )
            .await
            .unwrap();
        match outcome {
            DownloadOutcome::Complete(bytes) => assert_eq!(bytes, payload),
            DownloadOutcome::Cancelled => panic!("unexpected cancel"),
        }
        assert!(progress_seen);

        // Tampered hash must be rejected.
        let bad_hash = "0".repeat(64);
        assert!(
            client
                .download_verified(
                    &format!("{base}/asset.tar.gz"),
                    &bad_hash,
                    DownloadCancel::new(),
                    |_, _| {}
                )
                .await
                .is_err()
        );

        // Pre-cancelled token returns Cancelled immediately without network call.
        let cancelled = DownloadCancel::new();
        cancelled.cancel();
        let outcome = client
            .download_verified(&format!("{base}/asset.tar.gz"), &parsed_hash, cancelled, |_, _| {})
            .await
            .unwrap();
        assert!(matches!(outcome, DownloadOutcome::Cancelled));

        server.abort();
    }
}
