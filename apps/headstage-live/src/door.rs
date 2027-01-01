//! One program for each user: a second start asks the running one to open its window.
//!
//! They talk through a socket in the user's own runtime folder, which nobody else can open.

use std::fs;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const NAME: &str = "open-headstage.sock";
const OPEN: &str = "open";
const DONE: &str = "ok";
/// Longer than any answer or question.
const MOST: u64 = 1000;
/// A program that is just ending gets this many times `PAUSE` to go.
const TRIES: u32 = 30;
const PAUSE: Duration = Duration::from_millis(100);
/// Longest wait for one answer. The running program may still be starting.
const PATIENCE: Duration = Duration::from_secs(5);

/// Where the socket belongs, if the system has a folder for it.
pub fn path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::runtime_dir)
        .or_else(dirs::cache_dir)
        .map(|p| p.join(NAME))
}

pub enum Found {
    /// The running program opens its window.
    Running,
    /// No other program runs, and this one is now the one to ask.
    Door(Door),
}

/// Asks the running program for its window or takes its place.
///
/// # Errors
///
/// If one runs but cannot open its window, or if the socket cannot be made.
#[cfg(unix)]
pub fn knock_or_open(path: &Path) -> Result<Found, String> {
    for _ in 0..TRIES {
        match UnixStream::connect(path) {
            Ok(stream) => match ask(stream) {
                Ok(answer) if answer == DONE => return Ok(Found::Running),
                Ok(answer) if !answer.is_empty() => return Err(answer),
                // It is ending.
                Ok(_) => {}
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                Err(_) => {}
            },
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
                match Door::new(path, e.kind() == ErrorKind::ConnectionRefused) {
                    Ok(door) => return Ok(Found::Door(door)),
                    // Another one was quicker.
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(format!("{}: {e}", path.display())),
                }
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
        std::thread::sleep(PAUSE);
    }
    Err("Open Headstage is already running but does not answer".into())
}

#[cfg(unix)]
fn ask(mut stream: UnixStream) -> io::Result<String> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.write_all(format!("{OPEN}\n").as_bytes())?;
    line(&stream)
}

#[cfg(unix)]
fn line(stream: &UnixStream) -> io::Result<String> {
    let mut text = String::new();
    BufReader::new(stream.take(MOST)).read_line(&mut text)?;
    Ok(text.trim_end().to_owned())
}

/// The socket of the running program.
#[cfg(unix)]
pub struct Door {
    listener: UnixListener,
    key: Key,
}

/// Takes the socket away, unless it is another program's by now.
#[cfg(unix)]
#[derive(Clone)]
pub struct Key {
    path: PathBuf,
    id: (u64, u64),
}

#[cfg(unix)]
fn id(path: &Path) -> io::Result<(u64, u64)> {
    fs::symlink_metadata(path).map(|m| (m.dev(), m.ino()))
}

#[cfg(unix)]
impl Door {
    fn new(path: &Path, replace_stale: bool) -> io::Result<Self> {
        // Bind &new BEFORE unlinking any stale path so the filesystem cannot recycle the stale inode.
        let new = path.with_extension(std::process::id().to_string());
        let _ = fs::remove_file(&new);
        let listener = UnixListener::bind(&new)?;
        if replace_stale {
            let _ = fs::remove_file(path);
        }
        let made = fs::set_permissions(&new, fs::Permissions::from_mode(0o600))
            .and_then(|()| fs::hard_link(&new, path))
            .and_then(|()| id(path));
        let _ = fs::remove_file(&new);
        let key = Key {
            path: path.to_owned(),
            id: made?,
        };
        Ok(Self { listener, key })
    }

    pub fn key(&self) -> Key {
        self.key.clone()
    }

    /// Answers for as long as the program runs. `open` opens the window: `None` if the program
    /// is ending, or a sentence if it cannot.
    pub fn serve(self, open: impl Fn() -> Option<Result<(), String>>) {
        for stream in self.listener.incoming() {
            let Ok(mut stream) = stream else {
                std::thread::sleep(PAUSE);
                continue;
            };
            let _ = stream.set_read_timeout(Some(PATIENCE));
            let _ = stream.set_write_timeout(Some(PATIENCE));
            if !line(&stream).is_ok_and(|question| question == OPEN) {
                continue;
            }
            if let Some(result) = open() {
                let answer = result.err().unwrap_or_else(|| DONE.into());
                let _ = stream.write_all(format!("{answer}\n").as_bytes());
            }
        }
    }
}

#[cfg(unix)]
impl Key {
    pub fn remove(&self) {
        if id(&self.path).is_ok_and(|id| id == self.id) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(not(unix))]
pub struct Door {
    listener: std::net::TcpListener,
    key: Key,
}

#[cfg(not(unix))]
#[derive(Clone)]
pub struct Key {
    path: PathBuf,
    port: u16,
}

#[cfg(not(unix))]
pub fn knock_or_open(path: &Path) -> Result<Found, String> {
    if let Ok(port_str) = fs::read_to_string(path) {
        if let Ok(port) = port_str.trim().parse::<u16>() {
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            if let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)) {
                let _ = stream.set_read_timeout(Some(PATIENCE));
                let _ = stream.set_write_timeout(Some(PATIENCE));
                let _ = stream.write_all(format!("{OPEN}\n").as_bytes());
                let mut answer = String::new();
                if BufReader::new(stream.take(MOST)).read_line(&mut answer).is_ok() {
                    let answer = answer.trim_end();
                    if answer == DONE {
                        return Ok(Found::Running);
                    } else if !answer.is_empty() {
                        return Err(answer.to_owned());
                    }
                }
            }
        }
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("cannot bind local instance port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port();
    let _ = fs::write(path, format!("{port}\n"));
    Ok(Found::Door(Door {
        listener,
        key: Key {
            path: path.to_owned(),
            port,
        },
    }))
}

#[cfg(not(unix))]
impl Door {
    pub fn key(&self) -> Key {
        self.key.clone()
    }

    pub fn serve(self, open: impl Fn() -> Option<Result<(), String>>) {
        for stream in self.listener.incoming() {
            let Ok(mut stream) = stream else {
                std::thread::sleep(PAUSE);
                continue;
            };
            let _ = stream.set_read_timeout(Some(PATIENCE));
            let _ = stream.set_write_timeout(Some(PATIENCE));
            let mut text = String::new();
            if BufReader::new((&stream).take(MOST)).read_line(&mut text).is_err() {
                continue;
            }
            if text.trim_end() != OPEN {
                continue;
            }
            if let Some(result) = open() {
                let answer = result.err().unwrap_or_else(|| DONE.into());
                let _ = stream.write_all(format!("{answer}\n").as_bytes());
            }
        }
    }
}

#[cfg(not(unix))]
impl Key {
    pub fn remove(&self) {
        if fs::read_to_string(&self.path)
            .ok()
            .and_then(|s| s.trim().parse::<u16>().ok())
            == Some(self.port)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::room::tests::TempDir;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    fn door(path: &Path) -> Door {
        match knock_or_open(path) {
            Ok(Found::Door(door)) => door,
            Ok(Found::Running) => panic!("nobody runs"),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn a_second_start_opens_the_window_of_the_first() {
        let dir = TempDir::new("door");
        let path = dir.0.join("s");
        let first = door(&path);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        let key = first.key();
        let asked = Arc::new(AtomicU32::new(0));
        std::thread::spawn({
            let asked = asked.clone();
            move || {
                // It is busy ending the first time, and has no screen the third time.
                first.serve(|| match asked.fetch_add(1, Relaxed) {
                    0 => None,
                    1 => Some(Ok(())),
                    _ => Some(Err("no screen".into())),
                });
            }
        });
        assert!(matches!(knock_or_open(&path), Ok(Found::Running)));
        assert_eq!(asked.load(Relaxed), 2);
        assert!(knock_or_open(&path).is_err_and(|e| e == "no screen"));
        // Nothing else is answered.
        let mut stream = UnixStream::connect(&path).unwrap();
        stream.write_all(b"quit\n").unwrap();
        assert_eq!(line(&stream).unwrap(), "");
        assert_eq!(asked.load(Relaxed), 3);
        key.remove();
        assert!(!path.exists());
    }

    #[test]
    fn a_socket_left_behind_is_replaced() {
        let dir = TempDir::new("door-old");
        let path = dir.0.join("s");
        let old = door(&path);
        let key = old.key();
        drop(old);
        assert!(path.exists(), "as after a crash");
        let new = door(&path);
        key.remove();
        assert!(path.exists(), "the new one is not the old one's to remove");
        new.key().remove();
        assert!(!path.exists());
    }
}
