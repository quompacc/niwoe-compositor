//! Pictures for the screens, each in the rhythm of its own. Nothing is drawn
//! while nothing changes.

use std::time::{Duration, Instant};

use smithay::backend::drm::compositor::{FrameFlags, PrimaryPlaneElement};
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::drm::control::crtc;

use super::Real;
use super::screens::Lit;
use crate::state::{Screen, State};

/// Before trying again what did not work.
const RETRY: Duration = Duration::from_millis(500);
/// After so many failures in a row the screen is set up anew.
const MISSES: u32 = 4;
/// A picture that takes longer is lost. Some cards need three seconds to
/// switch a screen on.
const LOST: Duration = Duration::from_secs(8);

/// How long one picture stays.
fn beat(output: &Output) -> Duration {
    let rate = output.current_mode().map_or(60_000, |mode| mode.refresh);
    Duration::from_secs_f64(1000.0 / f64::from(rate.max(1_000)))
}

impl Real {
    fn on(&mut self, crtc: crtc::Handle) -> Option<&mut Lit> {
        self.lit.iter_mut().find(|lit| lit.crtc == crtc)
    }
}

impl State {
    pub(super) fn draw_screens(&mut self) {
        if self.resting {
            return;
        }
        for at in 0..self.monitors.len() {
            if self.monitors[at].redraw {
                self.draw_screen(at);
            }
        }
    }

    fn draw_screen(&mut self, at: usize) {
        let (output, asleep) = (self.output(at).clone(), self.asleep);
        // Behind another console nothing can be drawn; it is made up for later
        let Some(real) = self.real().filter(|r| r.drm.is_active()) else {
            return;
        };
        let Some(lit) = real.lit.iter_mut().find(|l| l.output == output) else {
            // Kept only for the windows: nothing of it can be seen
            self.monitors[at].redraw = false;
            return self.lock_shown(at);
        };
        if lit.waiting {
            return;
        }
        if asleep {
            if !lit.dark
                && let Err(error) = lit.compositor.clear()
            {
                tracing::warn!("{} stays on: {error}", output.name());
            }
            lit.dark = true;
            self.monitors[at].redraw = false;
            return self.lock_shown(at);
        }
        let crtc = lit.crtc;
        let veiled = self.lock.hides();
        match self.send_picture(at, crtc) {
            Ok(true) => {
                if let Some(lit) = self.real().and_then(|r| r.on(crtc)) {
                    (lit.waiting, lit.dark, lit.failed) = (true, false, false);
                    lit.veiled = veiled;
                    (lit.sent, lit.misses) = (Some(Instant::now()), 0);
                }
                self.watch(crtc);
                self.shown(at);
            }
            // The same picture as before
            Ok(false) => {
                self.lock_shown(at);
                // Whoever draws all the time still gets a beat
                self.rest(crtc, beat(&output), |state, crtc| {
                    if let Some(at) = state.rested(crtc) {
                        state.shown(at);
                    }
                });
            }
            Err(error) => {
                if let Some(lit) = self.real().and_then(|r| r.on(crtc))
                    && !std::mem::replace(&mut lit.failed, true)
                {
                    tracing::error!("no picture on {}: {error}", output.name());
                }
                if let Some(lit) = self.real().and_then(|r| r.on(crtc)) {
                    lit.misses += 1;
                    // Perhaps the card no longer is as we left it
                    if lit.misses.is_multiple_of(MISSES) {
                        lit.forget();
                    }
                }
                self.rest(crtc, RETRY, |state, crtc| {
                    if let Some(at) = state.rested(crtc) {
                        state.monitors[at].redraw = true;
                    }
                });
            }
        }
    }

    /// A picture on its way has to arrive. After a rest of the computer or
    /// trouble with the graphics card it may not, and nothing would ever be
    /// drawn again.
    fn watch(&mut self, crtc: crtc::Handle) {
        let lit = self.real().and_then(|r| r.on(crtc));
        if lit.is_none_or(|lit| std::mem::replace(&mut lit.watched, true)) {
            return;
        }
        let timer = Timer::from_duration(LOST);
        let set = self.events.insert_source(timer, move |_, (), state| {
            let Some(lit) = state.real().and_then(|r| r.on(crtc)) else {
                return TimeoutAction::Drop;
            };
            let Some(sent) = lit.sent else {
                lit.watched = false;
                return TimeoutAction::Drop;
            };
            let left = LOST.saturating_sub(sent.elapsed());
            if !left.is_zero() {
                return TimeoutAction::ToDuration(left);
            }
            tracing::warn!("{}: a picture never came", lit.output.name());
            lit.forget();
            lit.watched = false;
            state.dirty = true;
            TimeoutAction::Drop
        });
        if set.is_err()
            && let Some(lit) = self.real().and_then(|r| r.on(crtc))
        {
            lit.watched = false;
        }
    }

    /// Whether there was anything new to send.
    fn send_picture(&mut self, at: usize, crtc: crtc::Handle) -> Result<bool, String> {
        let (pieces, ground) = (self.pieces(at), self.ground());
        let Screen::Real(real) = &mut self.screen else {
            return Ok(false);
        };
        let Real { renderer, lit, .. } = &mut **real;
        let Some(lit) = lit.iter_mut().find(|l| l.crtc == crtc) else {
            return Ok(false);
        };
        // The pointer alone, and a film alone, need no drawing
        let flags =
            FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT | FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT;
        let compositor = &mut lit.compositor;
        let frame = compositor
            .render_frame(renderer, &pieces, ground, flags)
            .map_err(|e| e.to_string())?;
        if frame.is_empty {
            return Ok(false);
        }
        if frame.needs_sync()
            && let PrimaryPlaneElement::Swapchain(drawn) = &frame.primary_element
        {
            let _ = drawn.sync.wait();
        }
        drop(frame);
        compositor.queue_frame(()).map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// Do nothing on a screen for a while, then something.
    fn rest(
        &mut self,
        crtc: crtc::Handle,
        time: Duration,
        then: impl Fn(&mut Self, crtc::Handle) + 'static,
    ) {
        let timer = Timer::from_duration(time);
        let set = self.events.insert_source(timer, move |_, (), state| {
            then(state, crtc);
            TimeoutAction::Drop
        });
        if let Some(lit) = self.real().and_then(|r| r.on(crtc)) {
            lit.waiting = set.is_ok();
        }
    }

    /// The next picture may come. Gives which screen it is.
    fn rested(&mut self, crtc: crtc::Handle) -> Option<usize> {
        let lit = self.real()?.on(crtc)?;
        lit.waiting = false;
        let output = lit.output.clone();
        self.monitor_of(&output)
    }

    /// The screen shows the picture sent last.
    pub(super) fn vblank(&mut self, crtc: crtc::Handle) {
        let Some(lit) = self.real().and_then(|r| r.on(crtc)) else {
            return;
        };
        lit.sent = None;
        let beat = beat(&lit.output);
        let early = lit.last.map(|last| beat.saturating_sub(last.elapsed()));
        // Screens that are none, as in a virtual machine, know no rhythm
        match early.filter(|early| *early > beat / 2) {
            Some(early) => self.rest(crtc, early, Self::arrived),
            None => self.arrived(crtc),
        }
    }

    fn arrived(&mut self, crtc: crtc::Handle) {
        let Some(lit) = self.real().and_then(|r| r.on(crtc)) else {
            return;
        };
        if lit.last.is_none() {
            tracing::info!("{}: first picture", lit.output.name());
        }
        lit.last = Some(Instant::now());
        if let Err(error) = lit.compositor.frame_submitted() {
            tracing::warn!("{}: {error}", lit.output.name());
        }
        let veiled = std::mem::take(&mut lit.veiled);
        if let Some(at) = self.rested(crtc).filter(|_| veiled) {
            self.lock_shown(at);
        }
    }
}
