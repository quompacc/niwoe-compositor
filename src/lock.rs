//! The session lock (`ext-session-lock-v1`). The lock screen is a program of
//! its own; here is what keeps everything else out while it is there.
//!
//! From the moment a program asks for the lock no key and no click reaches
//! anything but the lock screen. The windows stay in the picture until the
//! lock screen has drawn, so nothing flashes, but a moment at most. The
//! program hears "locked" once a picture without them is out.
//!
//! Only the lock screen itself can unlock. If it dies, even before it was
//! there, the session stays locked and a new lock screen is started.

use std::time::Duration;

use smithay::backend::input::InputTime;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::surface::render_elements_from_surface_tree;
use smithay::desktop::utils::{send_frames_surface_tree, under_from_surface_tree};
use smithay::desktop::{WindowSurfaceType, layer_map_for_output};
use smithay::input::pointer::CursorImageStatus;
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Size};
use smithay::wayland::session_lock::{
    LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
};

use crate::monitors::{View, has_picture, tell_scale};
use crate::scene::Piece;
use crate::state::State;

/// How long the lock screen may take to draw before the windows go anyway.
const PATIENCE: Duration = Duration::from_secs(1);
const LOCK_SCREEN: &str = "niwoe-lock";
/// The dialogs of `niwoe-polkit`.
const DIALOG: &str = "niwoe-polkit";
const CALLS: u32 = 5;
const AGAIN: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Lock {
    /// The lock was confirmed. Only an unlock ends this.
    locked: bool,
    /// The windows left the picture, or will with the next one.
    hidden: bool,
    /// To be told as soon as they have.
    asked: Option<SessionLocker>,
    /// The lock of the program that asked last.
    owner: Option<ExtSessionLockV1>,
    /// How often a new lock screen was started for one that died.
    calls: u32,
    /// One is being started.
    calling: bool,
    /// One for every screen.
    surfaces: Vec<(Output, LockSurface)>,
}

impl Lock {
    /// Nothing but the lock screen gets keys and clicks.
    pub fn is_closed(&self) -> bool {
        self.locked || self.asked.is_some()
    }

    /// Nothing but the lock screen is to be seen.
    pub fn hides(&self) -> bool {
        self.locked || self.hidden
    }

    /// Whether the one who asked for the lock is still there.
    fn is_owned(&self) -> bool {
        self.owner.as_ref().is_some_and(Resource::is_alive)
    }

    /// The one that gets the keys while the user is on this screen.
    pub fn focus(&self, output: &Output) -> Option<&WlSurface> {
        let first = self.surfaces.first().map(|(_, s)| s.wl_surface());
        self.on(output).or(first)
    }

    fn on(&self, output: &Output) -> Option<&WlSurface> {
        let of = self.surfaces.iter().find(|(o, _)| o == output);
        of.map(|(_, s)| s.wl_surface())
    }

    /// The screen a surface of the lock screen is for.
    pub fn monitor(&self, surface: &WlSurface) -> Option<&Output> {
        let of = self
            .surfaces
            .iter()
            .find(|(_, s)| s.wl_surface() == surface);
        of.map(|(output, _)| output)
    }

    /// A screen is gone.
    pub fn forget(&mut self, output: &Output) {
        self.surfaces.retain(|(o, _)| o != output);
    }
}

impl SessionLockHandler for State {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.protocols.lock
    }

    fn lock(&mut self, asked: SessionLocker) {
        if self.lock.is_owned() {
            // Dropping it says no
            return;
        }
        let owner = asked.ext_session_lock().clone();
        self.lock.owner = Some(owner.clone());
        self.lock.asked = Some(asked);
        self.lock.surfaces.clear();
        for monitor in &mut self.monitors {
            monitor.veiled = false;
        }
        self.let_all_go();
        self.close_dialogs();
        let timer = Timer::from_duration(PATIENCE);
        let added = self.events.insert_source(timer, move |_, (), state| {
            if state.lock.asked.is_some() && state.lock.owner.as_ref() == Some(&owner) {
                state.lock.hidden = true;
                state.dirty = true;
            }
            TimeoutAction::Drop
        });
        if let Err(error) = added {
            tracing::warn!("no timer for the lock: {error}");
            self.lock.hidden = true;
        }
        self.dirty = true;
    }

    fn unlock(&mut self) {
        self.lock = Lock::default();
        tracing::info!("unlocked");
        self.come_back();
    }

    fn new_surface(&mut self, surface: LockSurface, on: WlOutput) {
        if self.lock.owner.as_ref() != Some(surface.ext_session_lock()) {
            return;
        }
        let Some(output) = Output::from_resource(&on) else {
            return;
        };
        output.enter(surface.wl_surface());
        tell_scale(surface.wl_surface(), &output);
        self.lock.surfaces.push((output, surface));
        // The first size is sent by Smithay after this
        self.size_lock();
        self.focus_keyboard();
    }

    fn lock_destroyed(&mut self, lock: &ExtSessionLockV1) {
        if self.lock.owner.as_ref() == Some(lock) {
            self.give_up_lock();
        }
    }
}

impl State {
    /// Whatever the user holds or has open ends here.
    fn let_all_go(&mut self) {
        self.held = None;
        self.hud.pressed = None;
        self.hud.leave();
        self.dismiss_popups();
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), InputTime::now());
        }
        // A film may have hidden it
        self.cursor = CursorImageStatus::default_named();
        self.show_cursor();
        self.come_back();
        self.beat_unseen();
    }

    /// A question for a password or a touch of the key is not answered by
    /// whoever comes by while nobody can see it.
    fn close_dialogs(&self) {
        for monitor in &self.monitors {
            let layers = layer_map_for_output(&monitor.output);
            for layer in layers.layers().filter(|l| l.namespace() == DIALOG) {
                layer.layer_surface().send_close();
            }
        }
    }

    /// Keys and pointer go to whom they belong now.
    fn come_back(&mut self) {
        self.arrange();
        if let Some(pointer) = self.seat.get_pointer() {
            self.pointer_to(pointer.current_location(), InputTime::now());
        }
    }

    /// The program that asked is gone before it was told "locked". Whoever
    /// wanted the lock may have left already, so it holds all the same.
    fn give_up_lock(&mut self) {
        tracing::warn!("the lock screen went before it was there, the session is locked");
        self.lock = Lock {
            locked: true,
            calls: self.lock.calls,
            calling: self.lock.calling,
            ..Lock::default()
        };
        self.come_back();
        self.call_lock_screen();
    }

    /// Without a lock screen nobody could unlock: start one, a few times.
    fn call_lock_screen(&mut self) {
        if std::mem::replace(&mut self.lock.calling, true) {
            return;
        }
        let timer = Timer::from_duration(PATIENCE);
        let set = self.events.insert_source(timer, |_, (), state| {
            if !state.lock.is_closed() || state.lock.is_owned() {
                state.lock.calling = false;
                return TimeoutAction::Drop;
            }
            if state.lock.calls >= CALLS {
                tracing::error!("no lock screen comes up; another console still works");
                return TimeoutAction::Drop;
            }
            state.lock.calls += 1;
            state.spawn(LOCK_SCREEN);
            TimeoutAction::ToDuration(AGAIN)
        });
        self.lock.calling = set.is_ok();
    }

    /// After every round of events: is the lock screen still there?
    pub fn check_lock(&mut self) {
        if self.lock.asked.is_some() && !self.lock.is_owned() {
            self.give_up_lock();
        }
        let before = self.lock.surfaces.len();
        self.lock.surfaces.retain(|(_, s)| s.alive());
        if self.lock.surfaces.len() < before {
            self.come_back();
        }
        // However it went: before its first picture, or with its screen
        if self.lock.locked && !self.lock.is_owned() && !self.lock.calling {
            tracing::warn!("the lock screen is gone, the session stays locked");
            self.call_lock_screen();
        }
    }

    /// Whether this was the lock screen.
    pub fn lock_committed(&mut self, surface: &WlSurface) -> bool {
        if self.lock.monitor(surface).is_none() {
            return false;
        }
        // On every screen at once, so that none stays behind
        let mut all = self.monitors.iter().filter(|m| !m.absent);
        let ready = all.all(|m| self.lock.on(&m.output).is_some_and(has_picture));
        if ready {
            // This one works; the next that dies gets all its tries
            self.lock.calls = 0;
        }
        if ready && !self.lock.hidden {
            self.lock.hidden = true;
            self.come_back();
        }
        true
    }

    /// The lock screen covers every screen whole.
    pub fn size_lock(&self) {
        for (output, surface) in &self.lock.surfaces {
            if let Some(rect) = self.space.output_geometry(output) {
                let size = Size::from((rect.size.w.max(1) as u32, rect.size.h.max(1) as u32));
                surface.with_pending_state(|state| state.size = Some(size));
            }
        }
    }

    /// A screen has another size.
    pub fn resize_lock(&self) {
        self.size_lock();
        for (output, surface) in &self.lock.surfaces {
            tell_scale(surface.wl_surface(), output);
            surface.send_configure();
        }
    }

    pub fn lock_at(&self, at: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        let output = self.output(self.desk.place_at(at.x, at.y));
        let (surface, origin) = (self.lock.on(output)?, output.current_location());
        let kind = WindowSurfaceType::ALL;
        let (surface, corner) = under_from_surface_tree(surface, at, origin, kind)?;
        Some((surface, corner.to_f64()))
    }

    pub fn lock_pieces(&mut self, view: &View, out: &mut Vec<Piece>) {
        if let Some(surface) = self.lock.on(&self.monitors[view.at].output) {
            out.extend(render_elements_from_surface_tree::<_, Piece>(
                self.screen.renderer(),
                surface,
                (0, 0),
                view.scale,
                1.0,
                Kind::Unspecified,
            ));
        }
    }

    /// The picture of a screen is out. "Locked" is only said when none
    /// shows the windows any more.
    pub fn lock_shown(&mut self, at: usize) {
        self.monitors[at].veiled |= self.lock.hides();
        if self.lock.hides()
            && self.monitors.iter().all(|m| m.veiled || m.absent)
            && let Some(asked) = self.lock.asked.take()
        {
            self.lock.locked = true;
            asked.lock();
            tracing::info!("locked");
        }
    }

    /// The lock screen may draw its next picture.
    pub fn lock_frames(&self, at: usize) {
        let output = self.output(at);
        if let Some(surface) = self.lock.on(output) {
            let (output, time) = (output, self.started.elapsed());
            send_frames_surface_tree(surface, output, time, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
    }
}
