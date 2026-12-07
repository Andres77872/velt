use crate::util::{atomic_write, read_bounded};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_USAGE_BYTES: usize = 64 * 1024;
const MAX_USAGE_ENTRIES: usize = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandUsage {
    pub use_count: u32,
    pub last_used_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct UsageFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, CommandUsage>,
}

fn default_version() -> u32 {
    1
}

pub struct CommandUsageStore {
    path: Option<PathBuf>,
    entries: Mutex<BTreeMap<String, CommandUsage>>,
}

impl CommandUsageStore {
    /// Opens `<app_local_data_dir>/command_usage.json`. Missing or corrupted usage files never
    /// fail startup and reset cleanly to an empty map.
    pub fn open(path: PathBuf) -> Self {
        let entries = read_bounded(&path, MAX_USAGE_BYTES)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<UsageFile>(&bytes).ok())
            .filter(|file| file.version == 1)
            .map(|mut file| {
                if file.entries.len() > MAX_USAGE_ENTRIES {
                    file.entries.clear();
                }
                file.entries
            })
            .unwrap_or_default();
        Self {
            path: Some(path),
            entries: Mutex::new(entries),
        }
    }

    pub fn in_memory() -> Self {
        Self {
            path: None,
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn snapshot(&self) -> BTreeMap<String, CommandUsage> {
        self.entries.lock().unwrap().clone()
    }

    pub fn record_use(&self, id: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        let payload = {
            let mut map = self.entries.lock().unwrap();
            if !map.contains_key(id)
                && map.len() >= MAX_USAGE_ENTRIES
                && let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, usage)| usage.last_used_ms)
                    .map(|(key, _)| key.clone())
            {
                map.remove(&oldest);
            }
            let entry = map.entry(id.to_owned()).or_default();
            entry.use_count = entry.use_count.saturating_add(1);
            entry.last_used_ms = now;
            self.path.as_ref().and_then(|_| {
                serde_json::to_vec(&UsageFile {
                    version: 1,
                    entries: map.clone(),
                })
                .ok()
            })
        };
        if let (Some(path), Some(bytes)) = (&self.path, payload) {
            let _ = atomic_write(path, &bytes);
        }
    }

    pub fn remove(&self, id: &str) {
        let payload = {
            let mut map = self.entries.lock().unwrap();
            if map.remove(id).is_none() {
                return;
            }
            self.path.as_ref().and_then(|_| {
                serde_json::to_vec(&UsageFile {
                    version: 1,
                    entries: map.clone(),
                })
                .ok()
            })
        };
        if let (Some(path), Some(bytes)) = (&self.path, payload) {
            let _ = atomic_write(path, &bytes);
        }
    }
}
