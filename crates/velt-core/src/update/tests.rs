use super::*;
use std::{fs, process::Command};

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
        validate_release_url("https://github.com/Andres77872/velt/releases/tag/v0.1.2").is_some()
    );
    assert!(
        validate_release_url("http://github.com/Andres77872/velt/releases/tag/v0.1.2").is_none()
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
        .current_dir(root.path())
        .arg("-C")
        .arg("stage")
        .arg("-czf")
        .arg("velt_0.1.2_linux_amd64.tar.gz")
        .arg("velt_0.1.2_linux_amd64")
        .status()
        .unwrap();
    assert!(status.success());

    let bin_dir = root.path().join("bin");
    let data_home = root.path().join("share");
    fs::create_dir_all(&bin_dir).unwrap();
    let target_bin = bin_dir.join("velt");
    fs::write(&target_bin, b"old-velt-binary").unwrap();

    install_quick_archive_bytes(
        &target_bin,
        &data_home,
        "0.1.2",
        &fs::read(&archive).unwrap(),
    )
    .unwrap();
    assert_eq!(fs::read(&target_bin).unwrap(), b"new-velt-binary");
    let stamp = fs::read_to_string(data_home.join("io.velt.desktop/.installed-version")).unwrap();
    assert!(stamp.starts_with("0.1.2 "));
    assert!(stamp.contains(&sha256_hex(b"new-velt-binary")));
    let desktop =
        fs::read_to_string(data_home.join("applications/io.velt.desktop.desktop")).unwrap();
    let target_str = target_bin.display().to_string();
    let expected_exec = if target_str
        .chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '\'' || c == '\\')
    {
        let escaped = target_str.replace('\\', "\\\\").replace('"', "\\\"");
        format!("Exec=\"{escaped}\" --show")
    } else {
        format!("Exec={target_str} --show")
    };
    assert!(desktop.contains(&expected_exec));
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
    let manifest =
        r#"{"version":"0.1.2","pub_date":"2026-12-03T12:00:00Z","notes":"- Added updates"}"#;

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
        .fetch_checksum(
            &format!("{base}/checksums.txt"),
            "velt_0.1.2_linux_amd64.tar.gz",
        )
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
        .download_verified(
            &format!("{base}/asset.tar.gz"),
            &parsed_hash,
            cancelled,
            |_, _| {},
        )
        .await
        .unwrap();
    assert!(matches!(outcome, DownloadOutcome::Cancelled));

    server.abort();
}
