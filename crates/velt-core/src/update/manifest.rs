use super::{MAX_MANIFEST_BYTES, MAX_NOTES_BYTES, REPO_NAME, REPO_OWNER, ReleaseManifest, SemVer};
use serde::Deserialize;
use url::Url;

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
struct ClientAssets {
    #[serde(default)]
    velt: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    gpui: std::collections::BTreeMap<String, Vec<String>>,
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
    #[serde(default)]
    gpui_linux_amd64: Option<String>,
    #[serde(default)]
    assets: Option<ClientAssets>,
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
    let mut assets = raw.assets;
    // Only native releases publish the standard executable under this key.
    let velt_assets = assets
        .as_mut()
        .map(|a| std::mem::take(&mut a.velt))
        .unwrap_or_default();
    Some(ReleaseManifest {
        velt_assets,
        version,
        pub_date,
        notes: truncate_notes(&raw.notes, MAX_NOTES_BYTES),
        // Releases before the multi-client matrix only advertised Linux.
        gpui_assets: match (assets, raw.gpui_linux_amd64) {
            (Some(assets), _) => assets.gpui,
            (None, Some(name)) => [("linux_amd64".to_owned(), vec![name])].into(),
            (None, None) => Default::default(),
        },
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
    let end = trimmed.floor_char_boundary(max_bytes - ELLIPSIS.len());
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
        if cleaned == asset_name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    crate::util::sha256_hex(bytes)
}

pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> bool {
    expected_hex.len() == 64
        && expected_hex.bytes().all(|b| b.is_ascii_hexdigit())
        && sha256_hex(bytes).eq_ignore_ascii_case(expected_hex)
}
