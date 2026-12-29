//! Programs that keep the screens on, such as a film (`idle-inhibit`): as
//! long as the window can be seen, nobody counts as away.

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::IsAlive;
use smithay::wayland::idle_inhibit::IdleInhibitHandler;

use crate::hold::root;
use crate::layers::is_shown;
use crate::state::State;

impl IdleInhibitHandler for State {
    fn inhibit(&mut self, surface: WlSurface) {
        self.awake.push(surface);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        // Once for each time it asked
        if let Some(at) = self.awake.iter().position(|s| *s == surface) {
            self.awake.swap_remove(at);
        }
    }
}

impl State {
    /// After every round of events: does one of them count now?
    pub fn check_awake(&mut self) {
        self.awake.retain(IsAlive::alive);
        let seen = !self.lock.is_closed() && self.awake.iter().any(|s| self.is_seen(&root(s)));
        self.protocols.idle.set_is_inhibited(seen);
    }

    /// Whether a window or a part of the shell is on a screen now.
    fn is_seen(&self, root: &WlSurface) -> bool {
        if let Some(id) = self.id_of(root) {
            return self.desk.shown().any(|w| w.id == id);
        }
        self.layer_of(root).is_some_and(|layer| is_shown(&layer))
    }
}
