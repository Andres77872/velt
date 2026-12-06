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

/// Resolve a live integration test API key from process env first, then workspace `.env.test`.
#[allow(dead_code)]
pub fn live_test_key(names: &[&str]) -> Option<String> {
    for &name in names {
        if let Ok(val) = std::env::var(name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    let env_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".env.test");
    let raw = std::fs::read_to_string(env_path).ok()?;
    for line in raw.lines() {
        let line = line.trim().trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        let v = v.trim().trim_matches('"').trim_matches('\'');
        if names.contains(&k) && !v.is_empty() {
            return Some(v.to_owned());
        }
    }
    None
}
