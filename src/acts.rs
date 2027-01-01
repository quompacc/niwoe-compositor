//! What the user did last. It decides whether a window that opens, or that
//! wants to come forward, may take the keys: only one the user opened may.
//! Any other would catch what is being typed elsewhere.

use std::time::{Duration, Instant};

use smithay::input::keyboard::{Keysym, ModifiersState};
use smithay::reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface};

use crate::desk::Id;
use crate::state::State;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Text went into a window.
    Typed,
    /// A key that starts something in a window: Enter, or one with Ctrl.
    Confirmed,
    /// A press of the mouse in a window.
    Clicked,
    /// Something in the shell, or a key of the desktop.
    Asked,
}

impl Act {
    /// What a key does in a window. A key that is only held says nothing.
    fn of_key(sym: Keysym, keys: &ModifiersState) -> Option<Self> {
        if sym.is_modifier_key() {
            return None;
        }
        let enter = matches!(sym, Keysym::Return | Keysym::KP_Enter);
        Some(match enter || keys.ctrl || keys.alt || keys.logo {
            true => Self::Confirmed,
            false => Self::Typed,
        })
    }

    /// For how long a window may be an answer to it. Large programs take
    /// their time.
    fn lasts(self) -> Duration {
        Duration::from_secs(match self {
            Self::Typed => 0,
            Self::Confirmed => 5,
            Self::Clicked => 10,
            Self::Asked => 30,
        })
    }
}

#[derive(Debug, Default)]
pub struct Acts {
    last: Option<(Act, Instant)>,
    typed: Option<Instant>,
}

impl Acts {
    pub fn add(&mut self, act: Act, now: Instant) {
        self.last = Some((act, now));
        if act == Act::Typed {
            self.typed = Some(now);
        }
    }

    /// Whether a window that comes now can be what the user asked for.
    fn explain(&self, now: Instant) -> bool {
        self.last
            .is_none_or(|(act, at)| now.duration_since(at) < act.lasts())
    }

    /// Whether the user has gone on typing since.
    pub fn typed_since(&self, then: Instant) -> bool {
        self.typed.is_some_and(|at| at > then)
    }
}

impl State {
    /// A key that is not for the compositor.
    pub fn key_used(&mut self, sym: Keysym, keys: &ModifiersState) {
        if self.lock.is_closed() {
            return;
        }
        if let Some(act) = Act::of_key(sym, keys) {
            let act = self.layer_focus().map_or(act, |_| Act::Asked);
            self.acts.add(act, Instant::now());
        }
    }

    /// Whether the window may take the keys without being asked for by name.
    pub fn may_take_keys(&self, id: Id) -> bool {
        let Some(focus) = self.desk.focus().filter(|f| *f != id) else {
            return true;
        };
        let surface = |id| self.windows.get(&id).map(|k| k.toplevel().wl_surface());
        let (Some(has), Some(wants)) = (surface(focus), surface(id)) else {
            return true;
        };
        self.acts.explain(Instant::now()) || self.belongs(wants, has)
    }

    /// A window of the same program, such as its dialog.
    fn belongs(&self, wants: &WlSurface, has: &WlSurface) -> bool {
        let parent = self.id_of(wants).and_then(|id| {
            let top = self.windows.get(&id)?.toplevel();
            top.parent()
        });
        // All X11 programs come through one and the same
        parent.as_ref() == Some(has)
            || (wants.id().same_client_as(&has.id()) && !self.is_x11(wants))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(act: Act, seconds: u64) -> bool {
        let start = Instant::now();
        let mut acts = Acts::default();
        acts.add(act, start);
        acts.explain(start + Duration::from_secs(seconds))
    }

    #[test]
    fn who_types_keeps_the_keys() {
        assert!(!after(Act::Typed, 0) && !after(Act::Typed, 3600));
        // Going on typing ends what Enter allowed
        let start = Instant::now();
        let mut acts = Acts::default();
        acts.add(Act::Confirmed, start);
        acts.add(Act::Typed, start + Duration::from_secs(1));
        assert!(!acts.explain(start + Duration::from_secs(2)));
        assert!(acts.typed_since(start) && !acts.typed_since(start + Duration::from_secs(1)));
    }

    #[test]
    fn what_was_just_opened_gets_them() {
        assert!(after(Act::Confirmed, 4) && !after(Act::Confirmed, 6));
        assert!(after(Act::Clicked, 9) && !after(Act::Clicked, 11));
        assert!(after(Act::Asked, 29) && !after(Act::Asked, 31));
        // Right after logging in nothing was done yet
        assert!(Acts::default().explain(Instant::now()));
    }

    #[test]
    fn a_held_key_is_no_typing() {
        let none = ModifiersState::default();
        let ctrl = ModifiersState { ctrl: true, ..none };
        assert_eq!(Act::of_key(Keysym::Shift_L, &none), None);
        assert_eq!(Act::of_key(Keysym::a, &none), Some(Act::Typed));
        assert_eq!(Act::of_key(Keysym::space, &none), Some(Act::Typed));
        assert_eq!(Act::of_key(Keysym::Return, &none), Some(Act::Confirmed));
        assert_eq!(Act::of_key(Keysym::n, &ctrl), Some(Act::Confirmed));
    }
}
