//! Programs that hold the pointer: a game that turns with the mouse, or a
//! virtual machine that keeps it in its window. Only the program the user
//! works with may, and every way out of its window lets go.

use smithay::backend::input::InputTime;
use smithay::input::pointer::{PointerHandle, RelativeMotionEvent};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point};
use smithay::wayland::compositor::get_parent;
use smithay::wayland::pointer_constraints::{
    ConstraintRemove, PointerConstraint, PointerConstraintsHandler, with_pointer_constraint,
};

use crate::state::State;

/// How the pointer is held.
enum Hold {
    /// It does not move at all.
    Still,
    /// It stays on the surface.
    Inside,
}

/// The surface a part belongs to.
pub fn root(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

impl State {
    /// The mouse moved by so much. `raw` is without the speed the user chose.
    pub fn mouse_moved(
        &mut self,
        delta: Point<f64, Logical>,
        raw: Point<f64, Logical>,
        time: InputTime,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let at = pointer.current_location();
        let under = if self.lock.is_closed() || self.held.is_some() {
            None
        } else {
            self.surface_at(at)
        };
        let event = RelativeMotionEvent {
            delta,
            delta_unaccel: raw,
            time,
        };
        pointer.relative_motion(self, under.clone(), &event);
        let to = self.on_screen(at + delta);
        let held = under.and_then(|(surface, _)| Some((holding(&surface, &pointer)?, surface)));
        let stays = match held {
            Some((Hold::Still, _)) => true,
            Some((Hold::Inside, surface)) => self
                .surface_at(to)
                .is_none_or(|(there, _)| there != surface),
            None => false,
        };
        if stays {
            pointer.frame(self);
        } else {
            self.pointer_to(to, time);
        }
    }

    /// Let the program in use hold the pointer, if it asked to.
    pub fn let_hold(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Some(surface) = pointer.current_focus() else {
            return;
        };
        if self.is_used(&surface) {
            let at = pointer.current_location();
            let origin = self.surface_at(at).map(|(_, origin)| origin);
            with_pointer_constraint(&surface, &pointer, |hold| {
                let inside = |hold: &PointerConstraint| {
                    let spot = origin.map(|origin| (at - origin).to_i32_round());
                    let area = hold.region();
                    area.is_none_or(|area| spot.is_some_and(|spot| area.contains(spot)))
                };
                if let Some(hold) = hold.filter(|hold| !hold.is_active() && inside(hold)) {
                    hold.activate();
                }
            });
        }
    }

    /// Another window is in use now.
    pub fn end_hold(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if let Some(surface) = pointer.current_focus()
            && !self.is_used(&surface)
        {
            with_pointer_constraint(&surface, &pointer, |hold| {
                if let Some(hold) = hold.filter(|hold| hold.is_active()) {
                    hold.deactivate();
                }
            });
        }
    }

    fn is_used(&self, surface: &WlSurface) -> bool {
        let used = self.seat.get_keyboard().and_then(|k| k.current_focus());
        used.is_some_and(|used| root(&used) == root(surface))
    }
}

fn holding(surface: &WlSurface, pointer: &PointerHandle<State>) -> Option<Hold> {
    with_pointer_constraint(surface, pointer, |hold| {
        let hold = hold.filter(|hold| hold.is_active())?;
        Some(match &*hold {
            PointerConstraint::Locked(_) => Hold::Still,
            PointerConstraint::Confined(_) => Hold::Inside,
        })
    })
}

impl PointerConstraintsHandler for State {
    fn new_constraint(&mut self, _: &WlSurface, _: &PointerHandle<Self>) {
        self.let_hold();
    }

    /// The program draws a pointer of its own there while it holds ours.
    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        _: &PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        self.pointer_hint = Some((surface.clone(), location));
    }

    fn remove_constraint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        why: ConstraintRemove,
    ) {
        let hint = self.pointer_hint.take().filter(|(of, _)| of == surface);
        // Else the pointer is on its way out of the surface, and asking where
        // it is would wait for itself for ever
        let ConstraintRemove::Destroyed(PointerConstraint::Locked(_)) = why else {
            return;
        };
        let under = self.surface_at(pointer.current_location());
        if let (Some((_, spot)), Some((there, origin))) = (hint, under)
            && there == *surface
        {
            pointer.set_location(self.on_screen(origin + spot));
            self.dirty = true;
        }
    }
}
