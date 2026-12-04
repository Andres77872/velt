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
fn run_vault_op<T: Send + 'static>(
    op: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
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

#[cfg(target_os = "linux")]
impl Vault for NativeVault {
    fn get(&self, id: &str) -> Result<Secret> {
        let id = id.to_owned();
        run_vault_op(move || {
            use secret_service::{EncryptionType, blocking::SecretService};
            let service = SecretService::connect(EncryptionType::Dh).map_err(|_| unavailable())?;
            let result = service
                .search_items([("application", SERVICE), ("credential", id.as_str())].into())
                .map_err(|_| unavailable())?;
            let item = result.unlocked.first().ok_or_else(unavailable)?;
            let bytes = item.get_secret().map_err(|_| unavailable())?;
            String::from_utf8(bytes)
                .map(Secret::new)
                .map_err(|_| unavailable())
        })
    }

    fn put(&self, id: &str, secret: &str) -> Result<()> {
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
                    [("application", SERVICE), ("credential", id.as_str())].into(),
                    secret.as_bytes(),
                    false,
                    "text/plain",
                )
                .map(|_| ())
                .map_err(|_| unavailable())
        })
    }

    fn remove(&self, id: &str) {
        let id = id.to_owned();
        let _ = run_vault_op(move || {
            use secret_service::{EncryptionType, blocking::SecretService};
            if let Ok(service) = SecretService::connect(EncryptionType::Dh)
                && let Ok(items) =
                    service.search_items([("application", SERVICE), ("credential", id.as_str())].into())
            {
                for item in items.unlocked {
                    let _ = item.delete();
                }
            }
            Ok(())
        });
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
