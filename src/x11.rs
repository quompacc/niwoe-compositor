//! Programs for X11. The door to an X server is there from the start, the
//! server only once somebody knocks: `xwayland-satellite` runs it, and shows
//! its windows here like those of any other program.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};
use std::process::Command;

use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{
    Interest, LoopHandle, Mode, PostAction, RegistrationToken, channel,
};
use smithay::reexports::rustix::io::dup;

use crate::state::State;

const PROGRAM: &str = "xwayland-satellite";
const FOLDER: &str = "/tmp/.X11-unix";
/// Displays tried before giving up.
const DISPLAYS: u32 = 64;

/// A display number with its door. Both go when this does.
pub struct X11 {
    pub display: String,
    lock: PathBuf,
    socket: PathBuf,
    doors: [OwnedFd; 2],
    /// Waiting for somebody to knock.
    waiting: Vec<RegistrationToken>,
    ended: channel::Sender<()>,
}

impl Drop for X11 {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_file(&self.lock);
    }
}

impl X11 {
    pub fn open(events: &LoopHandle<'static, State>) -> io::Result<Self> {
        let folder = std::fs::DirBuilder::new().mode(0o1777).create(FOLDER);
        if let Err(error) = folder
            && error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(error);
        }
        let (number, lock) = take_number()?;
        let socket = PathBuf::from(format!("{FOLDER}/X{number}"));
        let doors = doors(&socket).inspect_err(|_| {
            let _ = std::fs::remove_file(&lock);
        })?;
        let (ended, server_ended) = channel::channel();
        let followed = events.insert_source(server_ended, |event, (), state| {
            if let channel::Event::Msg(()) = event {
                state.wait_for_x11();
            }
        });
        let x11 = Self {
            display: format!(":{number}"),
            lock,
            socket,
            doors,
            waiting: Vec::new(),
            ended,
        };
        followed.map_err(|error| io::Error::other(error.to_string()))?;
        Ok(x11)
    }
}

/// The first display nobody has, marked as ours the way X servers do it.
fn take_number() -> io::Result<(u32, PathBuf)> {
    for number in 0..DISPLAYS {
        let lock = PathBuf::from(format!("/tmp/.X{number}-lock"));
        let socket = PathBuf::from(format!("{FOLDER}/X{number}"));
        if left_behind(&lock) {
            // Somebody else's cannot be removed, then the number stays taken
            let _ = std::fs::remove_file(&socket);
            let _ = std::fs::remove_file(&lock);
        }
        // A socket without a lock may still have a server behind it
        if socket.exists() {
            continue;
        }
        let new = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o444)
            .open(&lock);
        match new {
            Ok(mut file) => {
                writeln!(file, "{:>10}", std::process::id())?;
                return Ok((number, lock));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("no free display"))
}

/// Whether the server that made this lock is gone: `/tmp` outlives a crash,
/// and here also a restart of the computer.
fn left_behind(lock: &Path) -> bool {
    let text = std::fs::read_to_string(lock).unwrap_or_default();
    let owner = text.trim().parse::<u32>();
    owner.is_ok_and(|pid| !Path::new(&format!("/proc/{pid}")).exists())
}

/// X programs knock at a file or at a name without one.
fn doors(socket: &Path) -> io::Result<[OwnedFd; 2]> {
    let name = SocketAddr::from_abstract_name(socket.as_os_str().as_encoded_bytes())?;
    let doors = [UnixListener::bind_addr(&name)?, UnixListener::bind(socket)?];
    Ok(doors.map(OwnedFd::from))
}

impl State {
    /// Offer X11. Without its program there is none, but all the rest.
    pub fn open_x11(&mut self) {
        match X11::open(&self.events) {
            Ok(x11) => self.x11 = Some(x11),
            Err(error) => return tracing::warn!("no X11 programs: {error}"),
        }
        self.wait_for_x11();
    }

    fn wait_for_x11(&mut self) {
        let Some(x11) = &mut self.x11 else { return };
        for door in &x11.doors {
            let Ok(door) = door.try_clone() else { continue };
            let source = Generic::new(door, Interest::READ, Mode::Level);
            let added = self.events.insert_source(source, |_, _, state| {
                state.start_x11();
                Ok(PostAction::Continue)
            });
            x11.waiting.extend(added.ok());
        }
    }

    /// Somebody knocked. The server opens, and we no longer listen.
    fn start_x11(&mut self) {
        let Some(x11) = &mut self.x11 else { return };
        for source in x11.waiting.drain(..) {
            self.events.remove(source);
        }
        // Copies, since only those are handed on to another program
        let Ok(doors) = x11
            .doors
            .iter()
            .map(|door| dup(door.as_fd()))
            .collect::<Result<Vec<_>, _>>()
        else {
            return;
        };
        let mut program = Command::new(PROGRAM);
        program
            .arg(&x11.display)
            .env("WAYLAND_DISPLAY", &self.socket)
            .env_remove("DISPLAY");
        for door in &doors {
            program.args(["-listenfd", &door.as_raw_fd().to_string()]);
        }
        match program.spawn() {
            Ok(mut server) => {
                let ended = x11.ended.clone();
                std::thread::spawn(move || {
                    let _ = server.wait();
                    // At once would be a storm if it cannot run at all
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let _ = ended.send(());
                });
            }
            // Asked again, it would fail again
            Err(error) => tracing::warn!("no X11 programs: {PROGRAM}: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_counts_as_long_as_its_owner_lives() {
        let lock = std::env::temp_dir().join(format!("niwoe-lock-{}", std::process::id()));
        std::fs::write(&lock, format!("{:>10}\n", std::process::id())).unwrap();
        assert!(!left_behind(&lock));
        // No process has a number this high
        std::fs::write(&lock, "2147483647\n").unwrap();
        assert!(left_behind(&lock));
        // Being written this moment
        std::fs::write(&lock, "").unwrap();
        assert!(!left_behind(&lock));
        std::fs::remove_file(&lock).unwrap();
        assert!(!left_behind(&lock));
    }
}
