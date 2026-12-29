//! One-time import. After the first launch the two processes own disjoint
//! settings, command libraries, usage counters, skills and keyring entries.
use anyhow::{Context, Result, ensure};
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};
use velt_core::{
    commands::{CommandUsageStore, Commands},
    config::{Config, Secret, Vault},
    locale::Language,
    skills::Skills,
};
#[cfg(target_os = "linux")]
use velt_desktop::vault::LinuxVault;
use velt_desktop::vault::NativeVault;

#[cfg(test)]
mod tests;

pub const APP_ID: &str = "io.velt.gpui";
const ORIGINAL: &str = "io.velt.desktop";
pub const DEFAULT_QUICK: &str = "Ctrl+Shift+F12";
pub const DEFAULT_CALL: &str = "Ctrl+Shift+F11";

// velt-core generates a fresh UUID for every new secret. An imported reference
// may be read in its original namespace, but replacement and deletion are local.
struct GpuiVault;
#[cfg(target_os = "linux")]
impl Vault for GpuiVault {
    fn get(&self, id: &str) -> velt_core::Result<Secret> {
        LinuxVault(APP_ID).get(id).or_else(|_| NativeVault.get(id))
    }
    fn put(&self, id: &str, key: &str) -> velt_core::Result<()> {
        LinuxVault(APP_ID).put(id, key)
    }
    fn remove(&self, id: &str) {
        LinuxVault(APP_ID).remove(id)
    }
}

// Keychain and Credential Manager use an account name per binding. Prefix
// new GPUI bindings, and never delete an imported Tauri credential.
#[cfg(not(target_os = "linux"))]
impl Vault for GpuiVault {
    fn get(&self, id: &str) -> velt_core::Result<Secret> {
        NativeVault
            .get(&format!("{APP_ID}/{id}"))
            .or_else(|_| NativeVault.get(id))
    }
    fn put(&self, id: &str, key: &str) -> velt_core::Result<()> {
        NativeVault.put(&format!("{APP_ID}/{id}"), key)
    }
    fn remove(&self, id: &str) {
        NativeVault.remove(&format!("{APP_ID}/{id}"))
    }
}

pub struct Storage {
    pub config: Config,
    pub skills: Skills,
    pub commands: Commands,
    pub usage: CommandUsageStore,
}

impl Storage {
    pub fn open() -> Result<Self> {
        let home = dirs::config_dir().context("Missing configuration directory")?;
        let data = dirs::data_local_dir().context("Missing data directory")?;
        Self::open_in(&home, &data)
    }

    fn open_in(home: &Path, data: &Path) -> Result<Self> {
        let base = home.join(APP_ID);
        let local = data.join(APP_ID);
        for dir in [&base, &local] {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            builder.mode(0o700);
            builder.recursive(true).create(dir)?;
        }
        let file = base.join("settings.json");
        let commands = base.join("commands.json");
        let usage = local.join("command_usage.json");
        let library = local.join("skills");
        let language = std::env::var("LANG")
            .ok()
            .filter(|v| v.starts_with("es"))
            .map(|_| Language::Spanish)
            .unwrap_or_default();
        if !file.try_exists()? {
            let original = home.join(ORIGINAL);
            let previous = data.join(ORIGINAL);
            // Stage the import and let Config validate the schema and strip any
            // invalid credential bindings before publishing the new settings.
            let stage = tempfile::tempdir_in(&base)?;
            let incoming = stage.path().join("settings.json");
            copy_once(&original.join("settings.json"), &incoming, 512 * 1024)?;
            let initial =
                Config::open_with_language(incoming.clone(), Box::new(GpuiVault), language)?;
            initial.set_shortcuts(DEFAULT_QUICK.into(), Some(DEFAULT_CALL.into()))?;
            initial.set_skipped_version(None)?;
            initial.record_update_check(0)?;
            copy_once(&original.join("commands.json"), &commands, 2 * 1024 * 1024)?;
            copy_once(&previous.join("command_usage.json"), &usage, 1024 * 1024)?;
            let originals = Skills::new(previous.join("skills"));
            fs::create_dir_all(&library)?;
            for skill in originals.list(&[]) {
                if !library.join(&skill.name).try_exists()? {
                    originals.export(&skill.name, &library)?;
                }
            }
            fs::rename(incoming, &file)?;
        }
        Ok(Self {
            config: Config::open_with_language(file, Box::new(GpuiVault), language)?,
            skills: Skills::new(library),
            commands: Commands::open(commands)?,
            usage: CommandUsageStore::open(usage),
        })
    }
}

fn copy_once(src: &Path, dest: &Path, limit: u64) -> Result<()> {
    if dest.try_exists()? || !src.try_exists()? {
        return Ok(());
    }
    ensure!(
        src.symlink_metadata()?.is_file(),
        "Expected a regular Velt data file"
    );
    let mut data = fs::File::open(src)?.take(limit + 1);
    let mut staged = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
    ensure!(
        io::copy(&mut data, &mut staged)? <= limit,
        "Velt data file exceeds its import limit"
    );
    staged.flush()?;
    staged.persist_noclobber(dest)?;
    Ok(())
}
