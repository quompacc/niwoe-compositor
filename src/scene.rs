//! Puts the picture together, from the front to the back.

use std::time::Duration;

use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::element::{
    AsRenderElements, Id as ElementId, Kind, render_elements,
};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::input::pointer::{CursorImageStatus, CursorImageSurfaceData};
use smithay::utils::{IsAlive, Physical, Point, Rectangle, Scale};
use smithay::wayland::compositor::with_states;

use crate::desk::{Mode, Rect, drop_at};
use crate::hud::{bar_rect, chips_rect};
use crate::state::{Held, State};
use crate::theme::{self, Color};

render_elements! {
    pub Piece<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Image=MemoryRenderBufferRenderElement<GlesRenderer>,
    Flat=SolidColorRenderElement,
}

fn flat(rect: &Rect, scale: f64, color: Color) -> Piece {
    let px = |v: f64| (v * scale).round() as i32;
    let (x, y) = (px(rect.x), px(rect.y));
    let size = (px(rect.right()) - x, px(rect.bottom()) - y);
    let place = Rectangle::new((x, y).into(), size.into());
    let kind = Kind::Unspecified;
    // Every picture is drawn whole, so nothing has to know it again
    SolidColorRenderElement::new(ElementId::new(), place, 0usize, color, kind).into()
}

/// A thin line round a window.
fn border(rect: &Rect, scale: f64, color: Color) -> impl Iterator<Item = Piece> {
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
        let point = |x: f64, y: f64| Point::<f64, Physical>::from((x * scale, y * scale));
        let renderer = self.screen.renderer();

        if let Some(rect) = chips_rect(&self.desk) {
            let chips = self.hud.chips(&self.desk);
            let at = point(rect.x, rect.y);
            let kind = Kind::Unspecified;
            let image = MemoryRenderBufferRenderElement::from_buffer(
                renderer, at, chips, None, None, None, kind,
            );
            out.extend(image.ok().map(Piece::from));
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
            let rect = self.desk.rect(win);
            if self.hud.over == Some(win.id) {
                let bar = self.hud.bar(win.mode == Mode::Filled);
                let at = bar_rect(&rect);
                let image = MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    point(at.x, at.y),
                    bar,
                    None,
                    None,
                    None,
                    Kind::Unspecified,
                );
                out.extend(image.ok().map(Piece::from));
            }
            let Some(at) = self.space.element_location(&known.window) else {
                continue;
            };
            let geometry = known.window.geometry();
            let corner = (at - geometry.loc)
                .to_f64()
                .to_physical(scale)
                .to_i32_round();
            // In front: some programs draw a shadow over the edge
            if !matches!(win.mode, Mode::Filled | Mode::Fullscreen) {
                let size = geometry.size.to_f64();
                let real = Rect::new(at.x.into(), at.y.into(), size.w, size.h);
                let active = focus == Some(win.id);
                let color = if active {
                    theme::ACTIVE
                } else {
                    theme::INACTIVE
                };
                out.extend(border(&real, scale, color));
            }
            let window: Vec<Piece> =
                known
                    .window
                    .render_elements(renderer, corner, Scale::from(scale), 1.0);
            out.extend(window);
            if let Some(place) = place.take() {
                out.push(flat(&place, scale, theme::PLACE));
            }
        }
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
        let output = &self.output;
        for window in self.space.elements() {
            let time = self.started.elapsed();
            window.send_frame(output, time, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
        if let CursorImageStatus::Surface(surface) = &self.cursor {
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

    /// After every round of events.
    pub fn tidy(&mut self) {
        self.space.refresh();
        self.popups.cleanup();
        let _ = self.display.flush_clients();
    }
}
