//! The computer is about to rest. NVIDIA's driver puts the graphics card away
//! while programs still run; what one of them draws in that moment may wait
//! for the card forever, and the program hangs. So nobody gets a beat to draw
//! from here on, and the screens keep their last picture, the lock screen.
//!
//! The shell has swayidle say so: `niwoe-compositor rest` once the session is
//! locked, `niwoe-compositor wake` when the computer is back.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::state::State;

/// On the socket these lines come where a request of niri would.
pub const REST: &str = "\"NiwoeRest\"";
pub const WAKE: &str = "\"NiwoeWake\"";
/// Nobody said that the rest is over. The time the computer sleeps does not
/// count; one that does not fall asleep gives up after 20 seconds.
const LONGEST: Duration = Duration::from_secs(30);
const ANSWER: Duration = Duration::from_secs(2);

/// The command line: says it to the compositor of this session.
pub fn say(line: &str) -> std::io::Result<()> {
    let path = std::env::var_os("NIRI_SOCKET").ok_or(std::io::ErrorKind::NotFound)?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(ANSWER))?;
    stream.write_all(format!("{line}\n").as_bytes())?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    if answer.contains("Ok") {
        Ok(())
    } else {
        Err(std::io::Error::other(answer))
    }
}

impl State {
    pub fn fall_quiet(&mut self) {
        if std::mem::replace(&mut self.resting, true) {
            return;
        }
        tracing::info!("nothing is drawn until the computer is back");
        self.rests += 1;
        let this = self.rests;
        let timer = Timer::from_duration(LONGEST);
        let set = self.events.insert_source(timer, move |_, (), state| {
            if state.resting && state.rests == this {
                tracing::warn!("nobody said that the computer is back");
                state.rested_enough();
            }
            TimeoutAction::Drop
        });
        // Without an end to it nothing would ever be drawn again
        self.resting = set.is_ok();
    }

    pub fn rested_enough(&mut self) {
        if std::mem::take(&mut self.resting) {
            self.dirty = true;
            self.beat_unseen();
        }
    }
}
