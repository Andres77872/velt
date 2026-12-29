use velt_core::{
    Error, Result,
    config::{Secret, Vault},
};

const SERVICE: &str = "io.velt.desktop";

pub struct NativeVault;

fn unavailable() -> Error {
    Error::message("error.vault_locked")
}

#[cfg(target_os = "macos")]
impl Vault for NativeVault {
    fn get(&self, id: &str) -> Result<Secret> {
        let bytes = security_framework::passwords::get_generic_password(SERVICE, id)
            .map_err(|_| unavailable())?;
        String::from_utf8(bytes)
            .map(Secret::new)
            .map_err(|_| unavailable())
    }

    fn put(&self, id: &str, secret: &str) -> Result<()> {
        security_framework::passwords::set_generic_password(SERVICE, id, secret.as_bytes())
            .map_err(|_| unavailable())
    }

    fn remove(&self, id: &str) {
        let _ = security_framework::passwords::delete_generic_password(SERVICE, id);
    }
}

#[cfg(target_os = "linux")]
fn run_vault_op<T: Send + 'static>(op: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    // `secret_service::blocking` uses `zbus::utils::block_on`, which drives a separate
    // Tokio runtime and panics if invoked on any thread already inside a Tokio runtime
    // (including async workers and `spawn_blocking` threads). Isolate onto a clean OS
    // thread whenever a Tokio runtime context is active on the caller thread.
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::Builder::new()
            .name("velt-vault".into())
            .spawn(op)
            .map_err(|_| unavailable())?
            .join()
            .map_err(|_| unavailable())?
    } else {
        op()
    }
}

/// A distinct Secret Service namespace for each installed Linux client.
#[cfg(target_os = "linux")]
pub struct LinuxVault(pub &'static str);

#[cfg(target_os = "linux")]
impl Vault for NativeVault {
    fn get(&self, id: &str) -> Result<Secret> {
        LinuxVault(SERVICE).get(id)
    }
    fn put(&self, id: &str, secret: &str) -> Result<()> {
        LinuxVault(SERVICE).put(id, secret)
    }
    fn remove(&self, id: &str) {
        LinuxVault(SERVICE).remove(id)
    }
}

#[cfg(target_os = "linux")]
impl Vault for LinuxVault {
    fn get(&self, id: &str) -> Result<Secret> {
        let name = self.0;
        let id = id.to_owned();
        run_vault_op(move || {
            use secret_service::{EncryptionType, blocking::SecretService};
            let service = SecretService::connect(EncryptionType::Dh).map_err(|_| unavailable())?;
            let result = service
                .search_items([("application", name), ("credential", id.as_str())].into())
                .map_err(|_| unavailable())?;
            let item = result.unlocked.first().ok_or_else(unavailable)?;
            let bytes = item.get_secret().map_err(|_| unavailable())?;
            String::from_utf8(bytes)
                .map(Secret::new)
                .map_err(|_| unavailable())
        })
    }

    fn put(&self, id: &str, secret: &str) -> Result<()> {
        let name = self.0;
        let id = id.to_owned();
        let secret = secret.to_owned();
        run_vault_op(move || {
            use secret_service::{EncryptionType, blocking::SecretService};
            let service = SecretService::connect(EncryptionType::Dh).map_err(|_| unavailable())?;
            let collection = service
                .get_default_collection()
                .map_err(|_| unavailable())?;
            if collection.is_locked().map_err(|_| unavailable())? {
                return Err(unavailable());
            }
            collection
                .create_item(
                    "Velt API credential",
                    [("application", name), ("credential", id.as_str())].into(),
                    secret.as_bytes(),
                    false,
                    "text/plain",
                )
                .map(|_| ())
                .map_err(|_| unavailable())
        })
    }

    fn remove(&self, id: &str) {
        let name = self.0;
        let id = id.to_owned();
        let _ = run_vault_op(move || {
            use secret_service::{EncryptionType, blocking::SecretService};
            if let Ok(service) = SecretService::connect(EncryptionType::Dh)
                && let Ok(items) = service
                    .search_items([("application", name), ("credential", id.as_str())].into())
            {
                for item in items.unlocked {
                    let _ = item.delete();
                }
            }
            Ok(())
        });
    }
}

#[cfg(any(target_os = "windows", test))]
mod win_chunks {
    use super::SERVICE;

    // Matches Win32 `CRED_MAX_CREDENTIAL_BLOB_SIZE` (`5 * 512`).
    pub(super) const MAX_BLOB_BYTES: usize = 2560;
    pub(super) const MAX_CHUNKS: usize = 8;
    const CHUNK_PREFIX: &[u8] = b"velt-chunks:v1:";

    pub(super) fn primary_target(id: &str) -> String {
        format!("{SERVICE}/{id}")
    }

    pub(super) fn chunk_target(id: &str, index: usize) -> String {
        format!("{SERVICE}/{id}#chunk-{index}")
    }

    pub(super) fn needs_chunking(bytes: &[u8]) -> bool {
        bytes.len() > MAX_BLOB_BYTES || bytes.starts_with(CHUNK_PREFIX)
    }

    pub(super) fn split_chunks(bytes: &[u8]) -> Option<Vec<&[u8]>> {
        let chunks: Vec<&[u8]> = if bytes.is_empty() {
            vec![b""]
        } else {
            bytes.chunks(MAX_BLOB_BYTES).collect()
        };
        (chunks.len() <= MAX_CHUNKS).then_some(chunks)
    }

    pub(super) fn encode_manifest(count: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(CHUNK_PREFIX.len() + 4);
        out.extend_from_slice(CHUNK_PREFIX);
        out.extend_from_slice(count.to_string().as_bytes());
        out
    }

    pub(super) fn parse_manifest(bytes: &[u8]) -> Option<usize> {
        let rest = bytes.strip_prefix(CHUNK_PREFIX)?;
        let count = std::str::from_utf8(rest).ok()?.parse::<usize>().ok()?;
        (1..=MAX_CHUNKS).contains(&count).then_some(count)
    }
}

#[cfg(target_os = "windows")]
mod win_cred {
    use super::{unavailable, win_chunks};
    use velt_core::{Result, config::Secret};
    use windows::{
        Win32::Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
        core::{PCWSTR, PWSTR},
    };
    use zeroize::Zeroizing;

    fn encode_wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn write_entry(target: &str, bytes: &[u8]) -> Result<()> {
        let mut target_w = encode_wide(target);
        let mut comment_w = encode_wide("Velt API credential");
        let mut user_w = encode_wide("Velt");
        let mut payload = Zeroizing::new(bytes.to_vec());
        let blob_size = u32::try_from(payload.len()).map_err(|_| unavailable())?;
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target_w.as_mut_ptr()),
            Comment: PWSTR(comment_w.as_mut_ptr()),
            CredentialBlobSize: blob_size,
            CredentialBlob: payload.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR(user_w.as_mut_ptr()),
            ..Default::default()
        };
        unsafe { CredWriteW(&cred, 0) }.map_err(|_| unavailable())
    }

    fn read_entry(target: &str) -> Result<Zeroizing<Vec<u8>>> {
        let target_w = encode_wide(target);
        let mut raw: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe { CredReadW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, None, &mut raw) }
            .map_err(|_| unavailable())?;
        if raw.is_null() {
            return Err(unavailable());
        }
        let result = unsafe {
            let cred = &*raw;
            let len = cred.CredentialBlobSize as usize;
            if len > 0 && cred.CredentialBlob.is_null() {
                Err(unavailable())
            } else {
                let copied = if len == 0 {
                    Vec::new()
                } else {
                    let bytes = std::slice::from_raw_parts(cred.CredentialBlob, len).to_vec();
                    std::ptr::write_bytes(cred.CredentialBlob, 0, len);
                    bytes
                };
                Ok(Zeroizing::new(copied))
            }
        };
        unsafe { CredFree(raw.cast()) };
        result
    }

    fn delete_entry(target: &str) {
        let target_w = encode_wide(target);
        unsafe {
            let _ = CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, None);
        }
    }

    pub(super) fn get(id: &str) -> Result<Secret> {
        let primary = read_entry(&win_chunks::primary_target(id))?;
        let raw = if let Some(count) = win_chunks::parse_manifest(&primary) {
            let mut combined =
                Zeroizing::new(Vec::with_capacity(count * win_chunks::MAX_BLOB_BYTES));
            for index in 1..=count {
                let part = read_entry(&win_chunks::chunk_target(id, index))?;
                combined.extend_from_slice(&part);
            }
            combined
        } else {
            primary
        };
        String::from_utf8(raw.to_vec())
            .map(Secret::new)
            .map_err(|_| unavailable())
    }

    pub(super) fn put(id: &str, secret: &str) -> Result<()> {
        let prev_chunks = read_entry(&win_chunks::primary_target(id))
            .ok()
            .and_then(|bytes| win_chunks::parse_manifest(&bytes))
            .unwrap_or(0);
        let bytes = secret.as_bytes();
        let new_chunks = if win_chunks::needs_chunking(bytes) {
            let chunks = win_chunks::split_chunks(bytes).ok_or_else(unavailable)?;
            let count = chunks.len();
            for (idx, chunk) in chunks.iter().enumerate() {
                let chunk_num = idx + 1;
                if let Err(err) = write_entry(&win_chunks::chunk_target(id, chunk_num), chunk) {
                    for rollback in 1..chunk_num {
                        delete_entry(&win_chunks::chunk_target(id, rollback));
                    }
                    return Err(err);
                }
            }
            let manifest = win_chunks::encode_manifest(count);
            if let Err(err) = write_entry(&win_chunks::primary_target(id), &manifest) {
                for rollback in 1..=count {
                    delete_entry(&win_chunks::chunk_target(id, rollback));
                }
                return Err(err);
            }
            count
        } else {
            write_entry(&win_chunks::primary_target(id), bytes)?;
            0
        };
        for stale in (new_chunks + 1)..=prev_chunks {
            delete_entry(&win_chunks::chunk_target(id, stale));
        }
        Ok(())
    }

    pub(super) fn remove(id: &str) {
        let primary = win_chunks::primary_target(id);
        let chunk_count = read_entry(&primary)
            .ok()
            .and_then(|bytes| win_chunks::parse_manifest(&bytes))
            .unwrap_or(0);
        delete_entry(&primary);
        for index in 1..=chunk_count {
            delete_entry(&win_chunks::chunk_target(id, index));
        }
    }
}

#[cfg(target_os = "windows")]
impl Vault for NativeVault {
    fn get(&self, id: &str) -> Result<Secret> {
        win_cred::get(id)
    }

    fn put(&self, id: &str, secret: &str) -> Result<()> {
        win_cred::put(id, secret)
    }

    fn remove(&self, id: &str) {
        win_cred::remove(id);
    }
}

#[cfg(test)]
mod common_tests {
    use super::win_chunks;

    #[test]
    fn windows_credential_chunking_handles_short_large_and_magic_prefixed_secrets() {
        assert!(!win_chunks::needs_chunking(b"sk-short-api-key"));
        assert!(win_chunks::needs_chunking(&vec![b'a'; 2561]));
        assert!(win_chunks::needs_chunking(b"velt-chunks:v1:99"));

        let large = vec![b'k'; 8192];
        let parts = win_chunks::split_chunks(&large).unwrap();
        assert_eq!(parts.len(), 4);
        assert!(
            parts
                .iter()
                .all(|chunk| chunk.len() <= win_chunks::MAX_BLOB_BYTES)
        );
        let reassembled: Vec<u8> = parts.into_iter().flatten().copied().collect();
        assert_eq!(reassembled, large);

        let manifest = win_chunks::encode_manifest(4);
        assert_eq!(win_chunks::parse_manifest(&manifest), Some(4));
        assert_eq!(win_chunks::parse_manifest(b"sk-normal-key"), None);
        assert_eq!(win_chunks::parse_manifest(b"velt-chunks:v1:0"), None);
        assert_eq!(win_chunks::parse_manifest(b"velt-chunks:v1:99"), None);
        assert_eq!(win_chunks::primary_target("abc"), "io.velt.desktop/abc");
        assert_eq!(
            win_chunks::chunk_target("abc", 2),
            "io.velt.desktop/abc#chunk-2"
        );
    }
}

#[cfg(all(test, target_os = "windows"))]
mod win_tests {
    use super::*;

    struct CleanupGuard(Vec<String>);

    impl Drop for CleanupGuard {
        fn drop(&mut self) {
            for id in &self.0 {
                NativeVault.remove(id);
            }
        }
    }

    #[test]
    fn windows_credential_manager_round_trips_short_and_large_secrets() {
        let short_id = format!("v1-win-short-{}", std::process::id());
        let large_id = format!("v1-win-large-{}", std::process::id());
        let _cleanup = CleanupGuard(vec![short_id.clone(), large_id.clone()]);
        let large_secret = "k".repeat(6000);

        NativeVault.put(&short_id, "synthetic-short-key").unwrap();
        assert_eq!(
            NativeVault.get(&short_id).unwrap().as_str(),
            "synthetic-short-key"
        );
        NativeVault.remove(&short_id);
        assert!(NativeVault.get(&short_id).is_err());

        NativeVault.put(&large_id, &large_secret).unwrap();
        assert_eq!(NativeVault.get(&large_id).unwrap().as_str(), large_secret);
        NativeVault.put(&large_id, "shrunk-key").unwrap();
        assert_eq!(NativeVault.get(&large_id).unwrap().as_str(), "shrunk-key");
        NativeVault.remove(&large_id);
        assert!(NativeVault.get(&large_id).is_err());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn vault_access_from_inside_tokio_runtime_does_not_panic() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            // Direct async worker call (previously panicked with "Cannot start a runtime from within a runtime")
            let h1 = tokio::spawn(async {
                let _ = NativeVault.get("velt-nonexistent-regression-check");
            });
            h1.await.unwrap();

            // `spawn_blocking` call (how Tauri `worker(...)` invokes `Config`)
            let h2 = tokio::task::spawn_blocking(|| {
                let _ = NativeVault.get("velt-nonexistent-regression-check");
            });
            h2.await.unwrap();
        });
    }

    #[test]
    #[ignore = "requires an isolated unlocked Secret Service session"]
    fn isolated_secret_service_round_trip() {
        assert_eq!(
            std::env::var("VELT_ISOLATED_VAULT_TEST").as_deref(),
            Ok("1")
        );
        let id = format!("v1-smoke-{}", std::process::id());
        NativeVault.put(&id, "synthetic-key").unwrap();
        let result = NativeVault.get(&id);
        NativeVault.remove(&id);
        assert_eq!(result.unwrap().as_str(), "synthetic-key");
        assert!(NativeVault.get(&id).is_err());
    }
}
