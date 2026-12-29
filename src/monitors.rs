//! The screens there are, each with a picture of its own. `monitors` and the
//! places of the desk stand in the same order.

use std::time::Duration;

use niwoe_config::OutputPositionConfig as At;
use smithay::backend::renderer::utils::with_renderer_surface_state;
use smithay::desktop::layer_map_for_output;
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Physical, Point, Rectangle, Transform};
use smithay::wayland::compositor::{
    TraversalAction, send_surface_state, with_surface_tree_downward,
};
use smithay::wayland::fractional_scale::with_fractional_scale;

use crate::desk::{Place, Rect, Shape, Wish, lay_out};
use crate::state::State;

/// So long programs may still ask for a screen that is gone.
const FAREWELL: Duration = Duration::from_secs(10);

pub struct Monitor {
    pub output: Output,
    global: GlobalId,
    /// Its picture is no longer right.
    pub redraw: bool,
    /// The number of its last picture, for those who copy it.
    pub picture: u64,
    /// The last picture had no windows, because of the lock.
    pub veiled: bool,
    /// It was unplugged, but there is no other one.
    pub absent: bool,
}

/// How things on the desk become pixels of one screen.
#[derive(Debug, Clone, Copy)]
pub struct View {
    pub at: usize,
    /// Of the screen, see `desk::Place`.
    pub number: u64,
    pub scale: f64,
    pub origin: Point<i32, Logical>,
    pub screen: Rect,
}

impl View {
    pub fn px(&self, at: Point<f64, Logical>) -> Point<i32, Physical> {
        let at = at - self.origin.to_f64();
        at.to_physical(self.scale).to_i32_round()
    }

    /// The same rectangle, counted from the corner of the screen.
    pub fn local(&self, rect: &Rect) -> Rect {
        let (x, y) = (f64::from(self.origin.x), f64::from(self.origin.y));
        Rect::new(rect.x - x, rect.y - y, rect.w, rect.h)
    }

    pub fn sees(&self, rect: &Rect) -> bool {
        let s = &self.screen;
        rect.x < s.right() && s.x < rect.right() && rect.y < s.bottom() && s.y < rect.bottom()
    }
}

impl State {
    pub fn add_monitor(&mut self, output: Output) {
        let global = output.create_global::<Self>(&self.display);
        self.space.map_output(&output, (0, 0));
        self.monitors.push(Monitor {
            output,
            global,
            redraw: true,
            picture: 0,
            veiled: false,
            absent: false,
        });
        // One kept only so that there is one
        if let Some(at) = self.monitors.iter().position(|m| m.absent) {
            self.drop_monitor(at);
        }
        self.use_kept_screens();
    }

    /// It was unplugged. The last one stays, so that the windows have a
    /// place until there is another.
    pub fn remove_monitor(&mut self, output: &Output) {
        let Some(at) = self.monitor_of(output) else {
            return;
        };
        if self.monitors.len() == 1 {
            self.monitors[at].absent = true;
        } else {
            self.drop_monitor(at);
            self.use_kept_screens();
        }
    }

    fn drop_monitor(&mut self, at: usize) {
        let gone = self.monitors.remove(at);
        for layer in layer_map_for_output(&gone.output).layers() {
            // The shell makes new ones for the screens there are
            layer.layer_surface().send_close();
        }
        self.lock.forget(&gone.output);
        self.space.unmap_output(&gone.output);
        gone.output.leave_all();
        // A program may be about to use it, and would be thrown out
        self.display.disable_global::<Self>(gone.global.clone());
        let timer = Timer::from_duration(FAREWELL);
        let _ = self.events.insert_source(timer, move |_, (), state| {
            state.display.remove_global::<Self>(gone.global.clone());
            TimeoutAction::Drop
        });
    }

    pub fn monitor_of(&self, output: &Output) -> Option<usize> {
        self.monitors.iter().position(|m| m.output == *output)
    }

    pub fn monitor_named(&self, name: &str) -> Option<usize> {
        self.monitors.iter().position(|m| m.output.name() == name)
    }

    /// The one a program means, or the one the user is on.
    pub fn monitor_asked(&self, output: Option<&WlOutput>) -> usize {
        let output = output.and_then(Output::from_resource);
        let at = output.and_then(|o| self.monitor_of(&o));
        at.unwrap_or_else(|| self.desk.here())
    }

    /// The one with the bar: the chosen one, else the leftmost.
    pub fn main_screen(&self) -> usize {
        let places = self.desk.places().iter().enumerate();
        let chosen = |name: &str| self.screen_kept(name).is_some_and(|k| k.primary);
        let rank = |place: &Place| (!chosen(&place.name), place.screen.x, place.screen.y);
        let first = places.min_by(|(_, a), (_, b)| {
            let (a, b) = (rank(a), rank(b));
            a.0.cmp(&b.0)
                .then(a.1.total_cmp(&b.1))
                .then(a.2.total_cmp(&b.2))
        });
        first.map_or(0, |(at, _)| at)
    }

    pub fn output(&self, at: usize) -> &Output {
        &self.monitors[at].output
    }

    pub fn view(&self, at: usize) -> View {
        let (output, place) = (self.output(at), &self.desk.places()[at]);
        View {
            at,
            number: place.number,
            scale: output.current_scale().fractional_scale(),
            origin: output.current_location(),
            screen: place.screen,
        }
    }

    /// Where the user wants the screens to lie.
    pub fn lay_out_screens(&mut self) {
        let mut all = Vec::new();
        for monitor in &self.monitors {
            let output = &monitor.output;
            let size = self.space.output_geometry(output).map(|g| g.size);
            let size = size.unwrap_or_default().to_f64();
            let wish = match self.screen_kept(&output.name()).map(|k| &k.position) {
                Some(At::Coord { x, y }) => Wish::At((*x).into(), (*y).into()),
                Some(At::RightOf(name)) => Wish::RightOf(name.clone()),
                Some(At::LeftOf(name)) => Wish::LeftOf(name.clone()),
                Some(At::Below(name)) => Wish::Below(name.clone()),
                Some(At::Above(name)) => Wish::Above(name.clone()),
                Some(At::Auto) | None => Wish::Auto,
            };
            all.push((output.name(), (size.w, size.h), wish));
        }
        for (monitor, (x, y)) in self.monitors.iter().zip(lay_out(&all)) {
            let at = Point::from((x as i32, y as i32));
            let output = &monitor.output;
            output.change_current_state(None, None, None, Some(at));
            self.space.map_output(output, at);
        }
        self.screens_changed();
    }

    /// A screen has another place, size or scale, or the bars of the shell
    /// take another part of it.
    pub fn screens_changed(&mut self) {
        let mut shapes: Vec<Shape> = Vec::new();
        for monitor in &self.monitors {
            let Some(whole) = self.space.output_geometry(&monitor.output) else {
                return;
            };
            let room = {
                let mut layers = layer_map_for_output(&monitor.output);
                layers.arrange();
                layers.non_exclusive_zone()
            };
            let room = Rectangle::new(whole.loc + room.loc, room.size);
            let rect = |r: Rectangle<i32, Logical>| {
                let r = r.to_f64();
                Rect::new(r.loc.x, r.loc.y, r.size.w, r.size.h)
            };
            shapes.push((monitor.output.name(), rect(whole), rect(room)));
        }
        self.desk.set_screens(&shapes);
        for known in self.windows.values_mut() {
            known.told = None;
        }
        self.tell_shell_scales();
        self.resize_lock();
        self.arrange();
    }

    fn tell_shell_scales(&self) {
        for monitor in &self.monitors {
            for layer in layer_map_for_output(&monitor.output).layers() {
                tell_scale(layer.wl_surface(), &monitor.output);
            }
        }
    }

    /// The screen a surface of a program is on, by its topmost surface.
    pub fn monitor_of_surface(&self, root: &WlSurface) -> usize {
        let window = self.id_of(root).and_then(|id| self.desk.get(id));
        let place = window.map(crate::desk::Win::place);
        place
            .or_else(|| self.layer_monitor(root))
            .or_else(|| self.lock.monitor(root).and_then(|o| self.monitor_of(o)))
            .unwrap_or_else(|| self.desk.here())
    }

    /// The smallest area with all screens in it.
    pub fn whole_desk(&self) -> Rectangle<i32, Logical> {
        let all = self.space.outputs();
        let all = all.filter_map(|o| self.space.output_geometry(o));
        all.reduce(Rectangle::merge).unwrap_or_default()
    }

    /// The nearest point that can be seen.
    pub fn on_screen(&self, at: Point<f64, Logical>) -> Point<f64, Logical> {
        let screen = self.desk.places()[self.desk.place_at(at.x, at.y)].screen;
        let inside = |v: f64, from: f64, to: f64| v.clamp(from, (to - 1.0).max(from));
        let x = inside(at.x, screen.x, screen.right());
        (x, inside(at.y, screen.y, screen.bottom())).into()
    }

    // ---- Pictures ------------------------------------------------------------

    /// After every round of events: which screens need a new picture.
    pub fn spread_dirt(&mut self) {
        if std::mem::take(&mut self.dirty) {
            for monitor in &mut self.monitors {
                monitor.redraw = true;
            }
        }
    }
}

/// Tell a surface, and all that belong to it, how large the screen shows it.
pub fn tell_scale(root: &WlSurface, output: &Output) {
    let scale = output.current_scale();
    let turn: Transform = output.current_transform();
    with_surface_tree_downward(
        root,
        (),
        |_, _, ()| TraversalAction::DoChildren(()),
        |surface, states, ()| {
            send_surface_state(surface, states, scale.integer_scale(), turn);
            with_fractional_scale(states, |s| s.set_preferred_scale(scale.fractional_scale()));
        },
        |_, _, ()| true,
    );
}

/// Whether a surface shows anything.
pub fn has_picture(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |s| s.buffer().is_some()) == Some(true)
}
