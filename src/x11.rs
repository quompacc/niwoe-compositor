//! Programs for X11. The door to an X server is there from the start, the
//! server only once somebody knocks: `xwayland-satellite` runs it, and shows
//! its windows here like those of any other program.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;

use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{
    Interest, LoopHandle, Mode, PostAction, RegistrationToken, channel,
};
use smithay::reexports::rustix::io::dup;
use smithay::reexports::rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, bind, socket_with,
};
use smithay::reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface};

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
    door: OwnedFd,
    /// Nobody answers there, so that programs come to the door.
    _name: OwnedFd,
    /// Waiting for somebody to knock.
    waiting: Option<RegistrationToken>,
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
        let (door, name) = door(&socket).inspect_err(|_| {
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
            door,
            _name: name,
            waiting: None,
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

/// X programs knock at a file, and before that at a name without one. That
/// name could be reached from a sandbox that may use the network but not
/// X11. So it is only taken, for nobody else to answer there: refused, a
/// program goes on to the file.
fn door(socket: &Path) -> io::Result<(OwnedFd, OwnedFd)> {
    let name = SocketAddrUnix::new_abstract_name(socket.as_os_str().as_encoded_bytes())?;
    let flags = SocketFlags::CLOEXEC;
    let taken = socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None)?;
    bind(&taken, &name)?;
    Ok((UnixListener::bind(socket)?.into(), taken))
}

impl State {
    /// Whether a window comes from an X11 program. They all share one
    /// connection, so that alone does not make two of them one program.
    pub fn is_x11(&self, surface: &WlSurface) -> bool {
        let client = surface.client();
        let pid = client.and_then(|c| c.get_credentials(&self.display).ok());
        let name = pid.and_then(|c| std::fs::read_to_string(format!("/proc/{}/comm", c.pid)).ok());
        // The system keeps only the first 15 letters
        name.is_some_and(|name| name.trim_end() == &PROGRAM[..15])
    }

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
        let Ok(door) = x11.door.try_clone() else {
            return;
        };
        let source = Generic::new(door, Interest::READ, Mode::Level);
        let added = self.events.insert_source(source, |_, _, state| {
            state.start_x11();
            Ok(PostAction::Continue)
        });
        x11.waiting = added.ok();
    }

    /// Somebody knocked. The server opens, and we no longer listen.
    fn start_x11(&mut self) {
        let Some(x11) = &mut self.x11 else { return };
        if let Some(source) = x11.waiting.take() {
            self.events.remove(source);
        }
        // A copy, since only that is handed on to another program
        let Ok(door) = dup(x11.door.as_fd()) else {
            return;
        };
        let mut program = Command::new(PROGRAM);
        program
            .arg(&x11.display)
            .env("WAYLAND_DISPLAY", &self.socket)
            .env_remove("DISPLAY");
        program.args(["-listenfd", &door.as_raw_fd().to_string()]);
        let ended = x11.ended.clone();
        let started = crate::programs::start(program, move || {
            // At once would be a storm if it cannot run at all
            std::thread::sleep(std::time::Duration::from_secs(1));
            let _ = ended.send(());
        });
        // Asked again, it would fail again
        if let Err(error) = started {
            tracing::warn!("no X11 programs: {PROGRAM}: {error}");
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

    #[test]
    fn programs_come_in_by_the_file_and_not_by_the_bare_name() {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::net::{SocketAddr, UnixStream};
        let path = std::env::temp_dir().join(format!("niwoe-door-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let doors = door(&path).unwrap();
        let name = SocketAddr::from_abstract_name(path.as_os_str().as_encoded_bytes()).unwrap();
        let refused = UnixStream::connect_addr(&name).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused);
        assert!(
            UnixListener::bind_addr(&name).is_err(),
            "nobody else can answer there"
        );
        assert!(UnixStream::connect(&path).is_ok());
        drop(doors);
        let _ = std::fs::remove_file(&path);
    }
}
