//! Starts other programs, with nothing of ours that would trouble them.

use std::io;
use std::process::Command;

use niwoe_sys::limits;

/// Start it. `ended` is called on another thread once it is over: someone
/// has to wait for it, or it stays behind as a zombie.
pub fn start(mut command: Command, ended: impl FnOnce() + Send + 'static) -> io::Result<()> {
    limits::usual_files(&mut command);
    let mut child = command.spawn()?;
    let waiter = std::thread::Builder::new().spawn(move || {
        let _ = child.wait();
        ended();
    });
    if let Err(error) = waiter {
        tracing::warn!("nobody waits for a program: {error}");
    }
    Ok(())
}
