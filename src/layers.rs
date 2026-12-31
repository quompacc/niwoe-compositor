//! The surfaces of the shell: its bar, menus, notifications, wallpaper.
//! They lie before or behind the windows, and a bar keeps room for itself.

use std::sync::atomic::{AtomicBool, Ordering};

use smithay::backend::renderer::Renderer;
use smithay::backend::renderer::utils::with_renderer_surface_state;
use smithay::desktop::{LayerSurface, WindowSurfaceType as Kind, layer_map_for_output};
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::wlr_layer::{
    KeyboardInteractivity, Layer, LayerSurface as Surface, LayerSurfaceData, WlrLayerShellHandler,
    WlrLayerShellState,
};

use crate::desk::Mode;
use crate::monitors::{View, tell_scale};
use crate::scene::Piece;
use crate::state::State;

/// A surface and where its corner is.
pub type Found = (WlSurface, Point<f64, Logical>);

impl WlrLayerShellHandler for State {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.protocols.layers
    }

    fn new_layer_surface(
        &mut self,
        surface: Surface,
        on: Option<WlOutput>,
        _: Layer,
        namespace: String,
    ) {
        let output = self.output(self.monitor_asked(on.as_ref()));
        let layer = LayerSurface::new(surface, namespace);
        tell_scale(layer.wl_surface(), output);
        if let Err(error) = layer_map_for_output(output).map_layer(&layer) {
            tracing::warn!("a surface of the shell has no place: {error}");
        }
    }

    fn layer_destroyed(&mut self, surface: Surface) {
        let is_it = |l: &&LayerSurface| *l.layer_surface() == surface;
        for monitor in &self.monitors {
            let mut map = layer_map_for_output(&monitor.output);
            let known = map.layers().find(is_it).cloned();
            if let Some(layer) = known {
                self.previews.leave(layer.namespace());
                map.unmap_layer(&layer);
            }
        }
        if self.on_layer.as_ref().is_some_and(|l| is_it(&l)) {
            self.on_layer = None;
        }
        self.screens_changed();
    }
}

/// Whether it has shown something; before that it takes no keys.
pub fn is_shown(layer: &LayerSurface) -> bool {
    layer.bbox().size.w > 0
}

/// Whether the surface had a picture before this commit and has none now.
fn went_away(surface: &WlSurface) -> bool {
    #[derive(Default)]
    struct HadPicture(AtomicBool);

    let has = with_renderer_surface_state(surface, |state| state.buffer().is_some());
    let has = has.unwrap_or_default();
    with_states(surface, |states| {
        let had = states
            .data_map
            .get_or_insert_threadsafe(HadPicture::default);
        had.0.swap(has, Ordering::Relaxed) && !has
    })
}

impl State {
    /// The shell drew something new, or wants another place.
    pub fn layer_committed(&mut self, surface: &WlSurface) {
        let Some(at) = self.layer_monitor(surface) else {
            return;
        };
        let gone = went_away(surface);
        let mut map = layer_map_for_output(self.output(at));
        let Some(layer) = map.layer_for_surface(surface, Kind::TOPLEVEL).cloned() else {
            return;
        };
        let before = map.non_exclusive_zone();
        map.arrange();
        let zone = map.non_exclusive_zone();
        drop(map);
        let configured = with_states(surface, |states| {
            let data = states.data_map.get::<LayerSurfaceData>();
            data.and_then(|d| d.lock().ok().map(|d| d.initial_configure_sent))
        });
        // A size is told when it asks to come back. Told now it would be that
        // of no place at all, and the next picture would start out with it
        if configured == Some(false) && !gone {
            layer.layer_surface().send_configure();
        }
        if zone != before {
            self.screens_changed();
        } else {
            self.focus_keyboard();
        }
    }

    pub fn layer_of(&self, surface: &WlSurface) -> Option<LayerSurface> {
        let map = layer_map_for_output(self.output(self.layer_monitor(surface)?));
        map.layer_for_surface(surface, Kind::TOPLEVEL).cloned()
    }

    /// The screen a surface of the shell is on.
    pub fn layer_monitor(&self, surface: &WlSurface) -> Option<usize> {
        self.monitors.iter().position(|monitor| {
            let map = layer_map_for_output(&monitor.output);
            map.layer_for_surface(surface, Kind::TOPLEVEL).is_some()
        })
    }

    /// Where a surface of the shell is on the desk.
    pub fn layer_place(&self, surface: &WlSurface) -> Option<Rectangle<i32, Logical>> {
        let output = self.output(self.layer_monitor(surface)?);
        let map = layer_map_for_output(output);
        let mut place = map.layer_geometry(map.layer_for_surface(surface, Kind::TOPLEVEL)?)?;
        place.loc += output.current_location();
        Some(place)
    }

    pub fn has_fullscreen(&self, place: usize) -> bool {
        let top = self.desk.shown_on(place).next_back();
        top.is_some_and(|w| w.mode == Mode::Fullscreen)
    }

    /// The topmost surface of these layers at a point.
    fn find_layer(
        &self,
        layers: &[Layer],
        at: Point<f64, Logical>,
        kind: Kind,
    ) -> Option<(LayerSurface, Found)> {
        let output = self.output(self.desk.place_at(at.x, at.y));
        let origin = output.current_location();
        let at = at - origin.to_f64();
        let map = layer_map_for_output(output);
        layers.iter().find_map(|layer| {
            map.layers_on(*layer).rev().find_map(|one| {
                let corner = map.layer_geometry(one)?.loc;
                // Only where it takes input: much of a surface may not
                let (surface, offset) = one.surface_under(at - corner.to_f64(), kind)?;
                Some((one.clone(), (surface, (offset + corner + origin).to_f64())))
            })
        })
    }

    fn front(&self, at: Point<f64, Logical>) -> &'static [Layer] {
        if self.has_fullscreen(self.desk.place_at(at.x, at.y)) {
            &[Layer::Overlay]
        } else {
            &[Layer::Overlay, Layer::Top]
        }
    }

    /// Something of the shell that lies over the windows.
    pub fn front_layer_at(&self, at: Point<f64, Logical>) -> Option<Found> {
        self.find_layer(self.front(at), at, Kind::ALL).map(|l| l.1)
    }

    /// Anything of the shell, where no window is in between.
    pub fn layer_at(&self, at: Point<f64, Logical>) -> Option<Found> {
        self.front_layer_at(at).or_else(|| {
            let back = [Layer::Bottom, Layer::Background];
            self.find_layer(&back, at, Kind::ALL).map(|l| l.1)
        })
    }

    pub fn layer_menu_at(&self, at: Point<f64, Logical>) -> bool {
        self.find_layer(self.front(at), at, Kind::POPUP).is_some()
    }

    /// A press on the shell gives it the keys if it wants them.
    pub fn layer_pressed(&mut self, at: Point<f64, Logical>) {
        let all = [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background];
        let found = self.find_layer(&all, at, Kind::ALL).map(|l| l.0);
        let wants = |l: &LayerSurface| {
            l.cached_state().keyboard_interactivity != KeyboardInteractivity::None
        };
        self.on_layer = found.filter(wants);
        self.focus_keyboard();
    }

    /// The surface of the shell the keys go to, if any.
    pub fn layer_focus(&self) -> Option<WlSurface> {
        let exclusive = |l: &&LayerSurface| {
            let wants = l.cached_state().keyboard_interactivity;
            wants == KeyboardInteractivity::Exclusive && is_shown(l)
        };
        let on = |at: usize| {
            let map = layer_map_for_output(self.output(at));
            let mut front = [Layer::Overlay, Layer::Top].into_iter();
            front.find_map(|layer| map.layers_on(layer).rev().find(exclusive).cloned())
        };
        // First where the user is
        let first = on(self.desk.here()).or_else(|| (0..self.monitors.len()).find_map(on));
        let clicked = self.on_layer.clone().filter(|l| {
            let wants = l.cached_state().keyboard_interactivity;
            wants != KeyboardInteractivity::None && is_shown(l)
        });
        first.or(clicked).map(|l| l.wl_surface().clone())
    }

    pub fn layer_pieces(&mut self, layer: Layer, view: &View, out: &mut Vec<Piece>) {
        let map = layer_map_for_output(&self.monitors[view.at].output);
        let renderer = self.screen.renderer();
        let context = renderer.context_id();
        let line = self.look.line(false);
        for one in map.layers_on(layer).rev() {
            let Some(place) = map.layer_geometry(one) else {
                continue;
            };
            let at = place.loc.to_physical_precise_round(view.scale);
            let (root, none) = (one.wl_surface(), Point::default());
            if is_shown(one) {
                let size = place.size.to_f64().to_physical(view.scale).to_i32_round();
                let card = Rectangle::new(at, size);
                self.previews
                    .put(one.namespace(), card, &context, view, line, out);
            }
            self.glass.menus(renderer, root, none, at, view, out);
            self.glass
                .surface(renderer, root, at, view, None, None, out);
        }
    }
}
