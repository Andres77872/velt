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
impl Vault for NativeVault {
    fn get(&self, id: &str) -> Result<Secret> {
        use secret_service::{EncryptionType, blocking::SecretService};
        let service = SecretService::connect(EncryptionType::Dh).map_err(|_| unavailable())?;
        let result = service
            .search_items([("application", SERVICE), ("credential", id)].into())
            .map_err(|_| unavailable())?;
        let item = result.unlocked.first().ok_or_else(unavailable)?;
        let bytes = item.get_secret().map_err(|_| unavailable())?;
        String::from_utf8(bytes)
            .map(Secret::new)
            .map_err(|_| unavailable())
    }

    fn put(&self, id: &str, secret: &str) -> Result<()> {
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
                [("application", SERVICE), ("credential", id)].into(),
                secret.as_bytes(),
                false,
                "text/plain",
            )
            .map(|_| ())
            .map_err(|_| unavailable())
    }

    fn remove(&self, id: &str) {
        use secret_service::{EncryptionType, blocking::SecretService};
        let Ok(service) = SecretService::connect(EncryptionType::Dh) else {
            return;
        };
        if let Ok(items) =
            service.search_items([("application", SERVICE), ("credential", id)].into())
        {
            for item in items.unlocked {
                let _ = item.delete();
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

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
