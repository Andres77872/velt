use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use velt_core::{
    Error, Result,
    config::{Secret, Vault},
};

#[derive(Clone, Default)]
pub struct TestVault(pub Arc<Mutex<HashMap<String, String>>>);

impl Vault for TestVault {
    fn get(&self, id: &str) -> Result<Secret> {
        self.0
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .map(Secret::new)
            .ok_or_else(|| Error::message("error.vault_locked"))
    }

    fn put(&self, id: &str, secret: &str) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .insert(id.to_owned(), secret.to_owned());
        Ok(())
    }

    fn remove(&self, id: &str) {
        self.0.lock().unwrap().remove(id);
    }
}
