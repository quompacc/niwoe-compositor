//! The session lock (`ext-session-lock-v1`). The lock screen is a program of
//! its own; here is what keeps everything else out while it is there.
//!
//! From the moment a program asks for the lock no key and no click reaches
//! anything but the lock screen. The windows stay in the picture until the
//! lock screen has drawn, so nothing flashes, but a moment at most. The
//! program hears "locked" once a picture without them is out.
//!
//! Only the lock screen itself can unlock. If it dies the session stays
//! locked, and a new lock screen may take over.

use std::time::Duration;

use smithay::backend::input::InputTime;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::surface::render_elements_from_surface_tree;
use smithay::backend::renderer::utils::with_renderer_surface_state;
use smithay::desktop::WindowSurfaceType;
use smithay::desktop::utils::{send_frames_surface_tree, under_from_surface_tree};
use smithay::input::pointer::CursorImageStatus;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Size};
use smithay::wayland::session_lock::{
    LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
};

use crate::scene::Piece;
use crate::state::State;

/// How long the lock screen may take to draw before the windows go anyway.
const PATIENCE: Duration = Duration::from_secs(1);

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
    surface: Option<LockSurface>,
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

    pub fn wl_surface(&self) -> Option<&WlSurface> {
        self.surface.as_ref().map(LockSurface::wl_surface)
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
        self.lock.surface = None;
        self.let_all_go();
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

    fn new_surface(&mut self, surface: LockSurface, _: WlOutput) {
        if self.lock.owner.as_ref() != Some(surface.ext_session_lock()) {
            return;
        }
        self.output.enter(surface.wl_surface());
        self.lock.surface = Some(surface);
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
    }

    /// Keys and pointer go to whom they belong now.
    fn come_back(&mut self) {
        self.arrange();
        if let Some(pointer) = self.seat.get_pointer() {
            self.pointer_to(pointer.current_location(), InputTime::now());
        }
    }

    /// The program that asked is gone before it was told "locked". What was
    /// locked before stays so.
    fn give_up_lock(&mut self) {
        let locked = self.lock.locked;
        self.lock = Lock {
            locked,
            ..Lock::default()
        };
        self.come_back();
    }

    /// After every round of events: is the lock screen still there?
    pub fn check_lock(&mut self) {
        if self.lock.asked.is_some() && !self.lock.is_owned() {
            self.give_up_lock();
        }
        if self.lock.surface.as_ref().is_some_and(|s| !s.alive()) {
            tracing::warn!("the lock screen is gone, the session stays locked");
            self.lock.surface = None;
            self.come_back();
        }
    }

    /// Whether this was the lock screen.
    pub fn lock_committed(&mut self, surface: &WlSurface) -> bool {
        if self.lock.wl_surface() != Some(surface) {
            return false;
        }
        let drawn = with_renderer_surface_state(surface, |s| s.buffer().is_some());
        if drawn == Some(true) && !self.lock.hidden {
            self.lock.hidden = true;
            self.come_back();
        }
        true
    }

    /// The lock screen covers the whole output.
    pub fn size_lock(&self) {
        let geometry = self.space.output_geometry(&self.output);
        if let (Some(surface), Some(rect)) = (&self.lock.surface, geometry) {
            let size = Size::from((rect.size.w.max(1) as u32, rect.size.h.max(1) as u32));
            surface.with_pending_state(|state| state.size = Some(size));
        }
    }

    /// The output has another size.
    pub fn resize_lock(&self) {
        self.size_lock();
        if let Some(surface) = &self.lock.surface {
            surface.send_configure();
        }
    }

    pub fn lock_at(&self, at: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        let surface = self.lock.wl_surface()?;
        let kind = WindowSurfaceType::ALL;
        let (surface, corner) = under_from_surface_tree(surface, at, (0, 0), kind)?;
        Some((surface, corner.to_f64()))
    }

    pub fn lock_pieces(&mut self, scale: f64, out: &mut Vec<Piece>) {
        if let Some(surface) = self.lock.wl_surface() {
            out.extend(render_elements_from_surface_tree::<_, Piece>(
                self.screen.renderer(),
                surface,
                (0, 0),
                scale,
                1.0,
                Kind::Unspecified,
            ));
        }
    }

    /// The picture is out.
    pub fn lock_shown(&mut self) {
        if self.lock.hides()
            && let Some(asked) = self.lock.asked.take()
        {
            self.lock.locked = true;
            asked.lock();
            tracing::info!("locked");
        }
        if let Some(surface) = self.lock.wl_surface() {
            let (output, time) = (&self.output, self.started.elapsed());
            send_frames_surface_tree(surface, output, time, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
    }
}
