//! One activation socket per profile, independent of the window lifetime.
use crate::identity;
use anyhow::{Context, Result, bail};
use async_channel::{Receiver, Sender};
use std::{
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
    pub fn parse(argv: &[String]) -> Result<Option<Self>> {
        let mut args = argv.iter().skip(1).map(String::as_str).filter(|s| {
            *s != "--portable" && !s.starts_with("--activation-token=") && !s.starts_with("-psn_")
        });
        let name = identity::command();
        let mode = match args.next() {
            None => Self::Panel,
            Some("--show") => Self::Quick,
            Some("--call") => Self::Call,
            Some("--settings") => Self::Settings,
            Some("--updates") => Self::Updates,
            Some("--stop-mic") => Self::StopMic,
            Some("--background") => Self::Background,
            Some("--quit") => Self::Quit,
            Some("--version" | "-V" | "version") => {
                let prefix = if identity::compat() { "" } else { "v" };
                println!("{name} {prefix}{}", identity::VERSION);
                return Ok(None);
            }
            Some("--font-license") => {
                print!("{}", include_str!("../fonts/OFL.txt"));
                return Ok(None);
            }
            Some("--help" | "-h") => {
                let (quick, call) = if identity::compat() {
                    (crate::storage::DEFAULT_QUICK, crate::storage::DEFAULT_CALL)
                } else {
                    (
                        velt_core::config::DEFAULT_SHORTCUT,
                        velt_core::config::DEFAULT_CALL_SHORTCUT,
                    )
                };
                println!(
                    "{name} [--portable] [--show | --call | --settings | --updates | --stop-mic | --background | --quit | --font-license]\n\
                    Open the full panel, toggle quick entry, start hidden, or quit.\n\
                    Default shortcuts: {quick} for quick entry and {call} for a call."
                );
                return Ok(None);
            }
            Some(_) => bail!("Unknown option. See {name} --help"),
        };
        if args.next().is_some() {
            bail!("Expected at most one action. See {name} --help");
        }
        Ok(Some(mode))
    }
}

pub type Activation = (Launch, Option<String>);

#[derive(Clone)]
pub struct Launcher(Sender<Activation>);

impl Launcher {
    pub fn try_send(&self, mode: Launch) -> Result<(), async_channel::TrySendError<Activation>> {
        self.0.try_send((mode, None))
    }

    #[cfg(target_os = "linux")]
    pub fn activate(&self, mode: Launch, token: Option<String>) {
        let _ = self.0.try_send((mode, token.filter(|s| valid_token(s))));
    }
}

fn valid_token(s: &str) -> bool {
    !s.is_empty() && s.len() < 1024 && !s.contains('\0')
}

pub struct Instance {
    _lock: File,
    pub launch: Launcher,
    path: PathBuf,
    pub requests: Receiver<Activation>,
}

impl Instance {
    pub fn start(mode: Launch, portable: Option<&std::path::Path>) -> Result<Option<Self>> {
        // Keep the socket path short even on removable media with long paths.
        let namespace = if let Some(root) = portable {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut hasher = DefaultHasher::new();
            root.canonicalize()?.hash(&mut hasher);
            format!("velt-{:016x}", hasher.finish())
        } else {
            identity::app_id().to_owned()
        };
        let dir = dirs::runtime_dir()
            .or_else(dirs::cache_dir)
            .context("Missing runtime/cache directory")?
            .join(namespace);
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
                    {
                        let message = vec![mode as u8];
                        #[cfg(target_os = "linux")]
                        let message = {
                            let mut bytes = message;
                            if let Ok(token) = std::env::var("XDG_ACTIVATION_TOKEN")
                                && valid_token(&token)
                            {
                                bytes.extend_from_slice(token.as_bytes());
                            }
                            bytes
                        };
                        UnixDatagram::unbound()?.send_to(&message, &path)?;
                    }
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
            tx.try_send((mode, None))?;
        }
        let launch = Launcher(tx.clone());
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
                let mut message = [0; 1025];
                while let Ok(n) = receive(&mut message) {
                    // The first byte stays compatible with existing launchers.
                    if n == 0 || n >= message.len() {
                        continue;
                    }
                    let token = if n == 1 {
                        None
                    } else if cfg!(target_os = "linux") {
                        let Ok(value) = std::str::from_utf8(&message[1..n]) else {
                            continue;
                        };
                        if !valid_token(value) {
                            continue;
                        }
                        Some(value.to_owned())
                    } else {
                        continue;
                    };
                    let mode = match &message[..1] {
                        [b] if *b == Launch::Quick as u8 => Launch::Quick,
                        [b] if *b == Launch::Panel as u8 => Launch::Panel,
                        [b] if *b == Launch::Quit as u8 => Launch::Quit,
                        [b] if *b == Launch::Call as u8 => Launch::Call,
                        [b] if *b == Launch::Settings as u8 => Launch::Settings,
                        [b] if *b == Launch::Updates as u8 => Launch::Updates,
                        [b] if *b == Launch::StopMic as u8 => Launch::StopMic,
                        _ => continue,
                    };
                    if tx.send_blocking((mode, token)).is_err() {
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
