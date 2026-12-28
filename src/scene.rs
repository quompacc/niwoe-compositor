//! Puts the picture together, from the front to the back.

use std::time::Duration;

use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::element::{Id as ElementId, Kind, render_elements};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::desktop::layer_map_for_output;
use smithay::input::pointer::{CursorImageStatus, CursorImageSurfaceData};
use smithay::utils::{IsAlive, Rectangle};
use smithay::wayland::compositor::with_states;

use smithay::wayland::shell::wlr_layer::Layer;

use crate::desk::{Mode, Rect, Win, drop_at};
use crate::glass::{Pane, Under};
use crate::hud::{bar_rect, chips_rect};
use crate::state::{Held, State};

render_elements! {
    pub Piece<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Image=MemoryRenderBufferRenderElement<GlesRenderer>,
    Flat=SolidColorRenderElement,
    Glass=Pane,
}

fn flat(rect: &Rect, scale: f64, color: [f32; 4]) -> Piece {
    let px = |v: f64| (v * scale).round() as i32;
    let (x, y) = (px(rect.x), px(rect.y));
    let size = (px(rect.right()) - x, px(rect.bottom()) - y);
    let place = Rectangle::new((x, y).into(), size.into());
    let kind = Kind::Unspecified;
    // Every picture is drawn whole, so nothing has to know it again
    SolidColorRenderElement::new(ElementId::new(), place, 0usize, color, kind).into()
}

/// A thin line round a window.
fn border(rect: &Rect, scale: f64, color: [f32; 4]) -> impl Iterator<Item = Piece> {
    let (r, w) = (rect.grown(1.0), 1.0);
    [
        Rect::new(r.x, r.y, r.w, w),
        Rect::new(r.x, r.bottom() - w, r.w, w),
        Rect::new(r.x, r.y, w, r.h),
        Rect::new(r.right() - w, r.y, w, r.h),
    ]
    .into_iter()
    .map(move |side| flat(&side, scale, color))
}

impl State {
    pub fn pieces(&mut self) -> Vec<Piece> {
        let scale = self.output.current_scale().fractional_scale();
        let mut out = Vec::new();
        self.pointer_piece(scale, &mut out);
        if self.lock.hides() {
            self.lock_pieces(scale, &mut out);
            return out;
        }
        let full = |w: &Win| w.mode == Mode::Fullscreen;
        let full = self.desk.shown().next_back().is_some_and(full);
        self.layer_pieces(Layer::Overlay, scale, &mut out);
        // Films and games lie over the bar
        if !full {
            self.layer_pieces(Layer::Top, scale, &mut out);
        }
        let renderer = self.screen.renderer();

        if let Some(rect) = chips_rect(&self.desk) {
            let chips = self.hud.chips(self.look.palette, &self.desk, scale);
            chips.put(
                renderer,
                (rect.x, rect.y),
                scale,
                &self.glass,
                None,
                &mut out,
            );
        }
        let focus = self.desk.focus();
        // The place a held window would take lies right below that window
        let mut place = None;
        if let (Some(Held::Window(_)), Some(pointer)) = (&self.held, self.seat.get_pointer())
            && !self.desk.is_arranged()
        {
            let at = pointer.current_location();
            let drop = drop_at(&self.desk.screen(), at.x, at.y);
            place = drop.map(|drop| self.desk.place_of(drop));
        }
        for win in self.desk.shown().rev() {
            let Some(known) = self.windows.get(&win.id) else {
                continue;
            };
            let Some(at) = self.space.element_location(&known.window) else {
                continue;
            };
            let geometry = known.window.geometry();
            let corner = (at - geometry.loc)
                .to_f64()
                .to_physical(scale)
                .to_i32_round();
            let root = known.toplevel().wl_surface();
            let whole = known.glass.then_some(geometry);
            if self.hud.over == Some(win.id) {
                let filled = win.mode == Mode::Filled;
                let bar = self.hud.bar(self.look.palette, filled, scale);
                let place = bar_rect(&self.desk.rect(win));
                let under = Under {
                    surface: root.clone(),
                    at: corner,
                    whole,
                };
                let (glass, under) = (&self.glass, Some(&under));
                bar.put(renderer, (place.x, place.y), scale, glass, under, &mut out);
            }
            // In front: some programs draw a shadow over the edge
            if !matches!(win.mode, Mode::Filled | Mode::Fullscreen) {
                let size = geometry.size.to_f64();
                let real = Rect::new(at.x.into(), at.y.into(), size.w, size.h);
                let color = self.look.line(focus == Some(win.id));
                out.extend(border(&real, scale, color));
            }
            let glass = &self.glass;
            glass.surface(renderer, root, geometry.loc, corner, scale, whole, &mut out);
            if let Some(place) = place.take() {
                out.push(flat(&place, scale, self.look.place()));
            }
        }
        if full {
            self.layer_pieces(Layer::Top, scale, &mut out);
        }
        self.layer_pieces(Layer::Bottom, scale, &mut out);
        self.layer_pieces(Layer::Background, scale, &mut out);
        out
    }

    /// Some programs draw their own pointer.
    fn pointer_piece(&mut self, scale: f64, out: &mut Vec<Piece>) {
        let CursorImageStatus::Surface(surface) = &self.cursor else {
            return;
        };
        let surface = surface.clone();
        if !surface.alive() {
            self.cursor = CursorImageStatus::default_named();
            return self.show_cursor();
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let hotspot = with_states(&surface, |states| {
            let data = states.data_map.get::<CursorImageSurfaceData>();
            data.and_then(|d| d.lock().ok().map(|d| d.hotspot))
        });
        let at = pointer.current_location() - hotspot.unwrap_or_default().to_f64();
        let at = at.to_physical(scale).to_i32_round();
        let renderer = self.screen.renderer();
        out.extend(render_elements_from_surface_tree::<_, Piece>(
            renderer,
            &surface,
            at,
            scale,
            1.0,
            Kind::Cursor,
        ));
    }

    /// The picture is out: programs may draw the next one.
    pub fn shown(&mut self) {
        self.lock_shown();
        // Behind the lock screen nobody has to draw
        if !self.lock.hides() {
            self.programs_shown();
        }
        if let CursorImageStatus::Surface(surface) = &self.cursor {
            let output = &self.output;
            smithay::desktop::utils::send_frames_surface_tree(
                surface,
                output,
                self.started.elapsed(),
                Some(Duration::ZERO),
                |_, _| Some(output.clone()),
            );
        }
        self.dirty = false;
    }

    fn programs_shown(&self) {
        let output = &self.output;
        for window in self.space.elements() {
            let time = self.started.elapsed();
            window.send_frame(output, time, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
        for layer in layer_map_for_output(output).layers() {
            let time = self.started.elapsed();
            layer.send_frame(output, time, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
    }

    /// After every round of events.
    pub fn tidy(&mut self) {
        self.space.refresh();
        self.popups.cleanup();
        self.check_lock();
        self.tell();
        let _ = self.display.flush_clients();
    }
}
