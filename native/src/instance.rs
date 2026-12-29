//! The prototype has its own residency, shortcut and activation socket. Never send
//! launch requests to the installed Velt process or take over its shortcut.
use anyhow::{Context, Result, bail};
use async_channel::{Receiver, Sender};
use std::{
    env,
    fs::{self, File},
    path::PathBuf,
};

#[cfg(windows)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::{fs::DirBuilderExt, net::UnixDatagram};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

#[derive(Clone, Copy, PartialEq)]
pub enum Launch {
    Panel,
    Quick,
    Quit,
    Background,
    Call,
    Settings,
    Updates,
    StopMic,
    Restart,
}

impl Launch {
    pub fn parse() -> Result<Option<Self>> {
        let mut args = env::args().skip(1);
        let mode = match args.next().as_deref() {
            None => Self::Panel,
            Some("--show") => Self::Quick,
            Some("--call") => Self::Call,
            Some("--settings") => Self::Settings,
            Some("--updates") => Self::Updates,
            Some("--stop-mic") => Self::StopMic,
            Some("--background") => Self::Background,
            Some("--quit") => Self::Quit,
            Some("--version" | "-V") => {
                println!("velt-gpui {}", env!("VELT_GPUI_VERSION"));
                return Ok(None);
            }
            Some("--help" | "-h") => {
                println!(
                    "velt-gpui [--show | --call | --settings | --updates | --stop-mic | --background | --quit]\n\
                    Open the full panel, toggle quick entry, start hidden, or quit.\n\
                    Default shortcuts: Ctrl+Shift+F12 for quick entry and Ctrl+Shift+F11 for a call."
                );
                return Ok(None);
            }
            Some(_) => bail!("Unknown option. See velt-gpui --help"),
        };
        if args.next().is_some() {
            bail!("Expected at most one option. See velt-gpui --help");
        }
        Ok(Some(mode))
    }
}

pub struct Instance {
    _lock: File,
    pub launch: Sender<Launch>,
    path: PathBuf,
    pub requests: Receiver<Launch>,
}

impl Instance {
    pub fn start(mode: Launch) -> Result<Option<Self>> {
        let dir = dirs::runtime_dir()
            .or_else(dirs::cache_dir)
            .context("Missing runtime/cache directory")?
            .join("io.velt.gpui");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.recursive(true).create(&dir)?;
        let path = dir.join("activate");
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("instance.lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                if mode != Launch::Background {
                    #[cfg(unix)]
                    UnixDatagram::unbound()?.send_to(&[mode as u8], &path)?;
                    #[cfg(windows)]
                    UnixStream::connect(&path)?.write_all(&[mode as u8])?;
                }
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        }
        if matches!(mode, Launch::Quit | Launch::StopMic) {
            return Ok(None);
        }
        // Only the process holding the lock can clear a stale socket after a crash.
        if path.exists() {
            fs::remove_file(&path)?;
        }
        #[cfg(unix)]
        let socket = UnixDatagram::bind(&path)?;
        // Windows 10+ implements AF_UNIX for streams only. Keep the endpoint
        // in the user's cache directory and accept the same one-byte controls.
        #[cfg(windows)]
        let socket = UnixListener::bind(&path)?;
        let (tx, requests) = async_channel::bounded(8);
        if mode != Launch::Background {
            tx.try_send(mode)?;
        }
        let launch = tx.clone();
        std::thread::Builder::new()
            .name("velt-activate".into())
            .spawn(move || {
                #[cfg(unix)]
                let receive = |message: &mut [u8]| socket.recv(message);
                #[cfg(windows)]
                let receive = |message: &mut [u8]| -> std::io::Result<usize> {
                    let (mut client, _) = socket.accept()?;
                    // A stalled client must not disable activation for the next one.
                    let count = client
                        .set_read_timeout(Some(std::time::Duration::from_secs(1)))
                        .and_then(|_| client.read(message))
                        .unwrap_or(0);
                    Ok(count)
                };
                let mut message = [0; 2];
                while let Ok(n) = receive(&mut message) {
                    let mode = match &message[..n] {
                        [b] if *b == Launch::Quick as u8 => Launch::Quick,
                        [b] if *b == Launch::Panel as u8 => Launch::Panel,
                        [b] if *b == Launch::Quit as u8 => Launch::Quit,
                        [b] if *b == Launch::Call as u8 => Launch::Call,
                        [b] if *b == Launch::Settings as u8 => Launch::Settings,
                        [b] if *b == Launch::Updates as u8 => Launch::Updates,
                        [b] if *b == Launch::StopMic as u8 => Launch::StopMic,
                        _ => continue,
                    };
                    if tx.send_blocking(mode).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Some(Self {
            _lock: lock,
            launch,
            path,
            requests,
        }))
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
