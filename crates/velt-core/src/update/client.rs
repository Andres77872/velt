use super::{
    LATEST_MANIFEST_URL, LATEST_RELEASE_URL, MAX_CHECKSUMS_BYTES, MAX_DOWNLOAD_BYTES,
    MAX_MANIFEST_BYTES, ReleaseManifest,
    manifest::{
        parse_checksum, parse_latest_manifest, parse_tag_from_release_url, release_tag_url,
        validate_download_url, validate_release_url,
    },
};
use crate::{Error, Result};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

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
            velt_assets: Default::default(),
            gpui_assets: Default::default(),
            release_url,
        })
    }

    pub async fn fetch_checksum(&self, checksums_url: &str, asset_name: &str) -> Result<String> {
        if validate_download_url(checksums_url, self.allow_local_http).is_none() {
            return Err(Error::message("error.update_download"));
        }
        let response =
            tokio::time::timeout(Duration::from_secs(15), self.http.get(checksums_url).send())
                .await
                .map_err(|_| Error::message("error.update_download"))?
                .map_err(|_| Error::message("error.update_download"))?;

        if !response.status().is_success() {
            return Err(Error::message("error.update_download"));
        }
        let bytes = read_bounded(response, MAX_CHECKSUMS_BYTES, Duration::from_secs(15))
            .await
            .map_err(|_| Error::message("error.update_download"))?;
        let text =
            String::from_utf8(bytes).map_err(|_| Error::message("error.update_signature"))?;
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

        let actual = format!("{:x}", hasher.finalize());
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
