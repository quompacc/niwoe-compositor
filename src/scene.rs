//! Puts the picture together, from the front to the back.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::element::texture::TextureRenderElement;
use smithay::backend::renderer::element::{Id as ElementId, Kind, render_elements};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::CommitCounter;
use smithay::desktop::{PopupManager, layer_map_for_output};
use smithay::input::pointer::CursorImageStatus;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::utils::{Physical, Point, Rectangle};

use smithay::wayland::shell::wlr_layer::Layer;

use crate::capture::cover;
use crate::desk::{Mode, Rect, drop_at};
use crate::glass::{Pane, Under};
use crate::hud::{bar_rect, chips_rect};
use crate::monitors::View;
use crate::round::{Cut, Ring, Shape};
use crate::shadow::Shadow;
use crate::state::{Held, Screen, State};

/// The beat of what nobody sees.
const UNSEEN: Duration = Duration::from_secs(1);

render_elements! {
    pub Piece<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Small=TextureRenderElement<GlesTexture>,
    Image=MemoryRenderBufferRenderElement<GlesRenderer>,
    Flat=SolidColorRenderElement,
    Glass=Pane,
    Dark=Shadow,
    Cut=Cut,
    Line=Ring,
}

/// Where that is on the screen, in its pixels.
fn pixels(rect: &Rect, view: &View) -> Rectangle<i32, Physical> {
    let rect = view.local(rect);
    let px = |v: f64| (v * view.scale).round() as i32;
    let (x, y) = (px(rect.x), px(rect.y));
    let size = (px(rect.right()) - x, px(rect.bottom()) - y);
    Rectangle::new((x, y).into(), size.into())
}

/// A plain area. `id` makes it the same one in the next picture.
fn flat(id: &ElementId, rect: &Rect, view: &View, color: [f32; 4]) -> Piece {
    let place = pixels(rect, view);
    let mut look = DefaultHasher::new();
    color.map(f32::to_bits).hash(&mut look);
    let look = CommitCounter::from(look.finish() as usize);
    let kind = Kind::Unspecified;
    SolidColorRenderElement::new(id.clone(), place, look, color, kind).into()
}

/// A thin line round a window.
fn border(ids: &[ElementId; 4], rect: &Rect, view: &View, color: [f32; 4]) -> [Piece; 4] {
    let (r, w) = (rect.grown(1.0), 1.0);
    let sides = [
        Rect::new(r.x, r.y, r.w, w),
        Rect::new(r.x, r.bottom() - w, r.w, w),
        Rect::new(r.x, r.y, w, r.h),
        Rect::new(r.right() - w, r.y, w, r.h),
    ];
    std::array::from_fn(|n| flat(&ids[n], &sides[n], view, color))
}

impl State {
    /// What one screen shows, from the front to the back.
    pub fn pieces(&mut self, at: usize) -> Vec<Piece> {
        self.monitors[at].redraw = false;
        let mut out = Vec::new();
        if self.asleep {
            return out;
        }
        let view = self.view(at);
        if matches!(self.screen, Screen::Real(_)) {
            self.whole_pointer(&view, Point::default(), &mut out);
        } else {
            // On another desktop that one draws the pointer
            self.program_pointer(&view, Point::default(), &mut out);
        }
        self.desktop_pieces(&view, &mut out);
        out
    }

    /// Everything but the pointer.
    pub fn desktop_pieces(&mut self, view: &View, out: &mut Vec<Piece>) {
        if self.lock.hides() {
            return self.lock_pieces(view, out);
        }
        self.make_previews(view);
        let full = self.has_fullscreen(view.at);
        self.layer_pieces(Layer::Overlay, view, out);
        // Films and games lie over the bar
        if !full {
            self.layer_pieces(Layer::Top, view, out);
        }
        let renderer = self.screen.renderer();

        if let Some(rect) = chips_rect(&self.desk) {
            let chips = self.hud.chips(self.look.palette, &self.desk, view.scale);
            chips.put(renderer, &rect, view, &self.glass, None, out);
        }
        let focus = self.desk.focus();
        // The place a held window would take lies right below that window
        let mut place = None;
        if let (Some(Held::Window(_)), Some(pointer)) = (&self.held, self.seat.get_pointer()) {
            let at = pointer.current_location();
            let on = self.desk.place_at(at.x, at.y);
            if on == view.at && !self.desk.is_arranged(on) {
                let drop = drop_at(&self.desk.places()[on].screen, at.x, at.y);
                place = drop.map(|drop| self.desk.place_of(on, drop));
            }
        }
        for win in self.desk.shown().rev() {
            let Some(known) = self.windows.get(&win.id) else {
                continue;
            };
            let Some(at) = self.space.element_location(&known.window) else {
                continue;
            };
            // With its menus, which may reach further than the window
            let all = known.window.bbox_with_popups().to_f64();
            let begin = known.window.geometry().loc;
            let corner = (at - begin).to_f64() + all.loc;
            let all = Rect::new(corner.x, corner.y, all.size.w, all.size.h);
            let active = focus == Some(win.id);
            let spread = !matches!(win.mode, Mode::Filled | Mode::Fullscreen);
            let cast = self.look.shadow(self.desk.is_lifted(win), active);
            let cast = cast.filter(|_| spread);
            let far = cast.map_or(1.0, |cast| cast.level.outer_extent().into());
            if !view.sees(&all.grown(far)) && !view.sees(&self.desk.rect(win).grown(far)) {
                continue;
            }
            let geometry = known.window.geometry();
            let at_px = view.px((at - geometry.loc).to_f64());
            let root = known.toplevel().wl_surface();
            let whole = known.glass.then_some(geometry);
            if self.hud.over == Some(win.id) {
                let filled = win.mode == Mode::Filled;
                let bar = self.hud.bar(self.look.palette, filled, view.scale);
                let place = bar_rect(&self.desk.rect(win));
                let under = Under {
                    surface: root.clone(),
                    at: at_px,
                    whole,
                };
                let (glass, under) = (&self.glass, Some(&under));
                bar.put(renderer, &place, view, glass, under, out);
            }
            let size = geometry.size.to_f64();
            let real = Rect::new(at.x.into(), at.y.into(), size.w, size.h);
            let corner = self.look.corner() as f32 * view.scale as f32;
            let shape = Shape {
                place: pixels(&real, view),
                corner: if spread { corner } else { 0.0 },
            };
            let round = (shape.corner > 0.0).then_some(shape);
            // In front: some programs draw a shadow over the edge
            if spread {
                let color = self.look.line(active);
                let outer = pixels(&real.grown(1.0), view);
                let ring = round.and_then(|r| self.rings.round(&known.lines[0], r, outer, color));
                match ring {
                    Some(ring) => out.push(ring.into()),
                    None => out.extend(border(&known.lines, &real, view, color)),
                }
            }
            let glass = &self.glass;
            let hidden = view.is_copy() && known.is_private();
            if hidden {
                for (popup, offset) in PopupManager::popups_for_surface(root) {
                    let (at, size) = ((at + offset).to_f64(), popup.geometry().size.to_f64());
                    let menu = Rect::new(at.x, at.y, size.w, size.h);
                    out.push(cover(pixels(&menu, view)));
                }
            } else {
                glass.menus(renderer, root, geometry.loc, at_px, view, out);
            }
            // In front of the window, or its glass would blur it into the edges
            if let Some(cast) = cast {
                let shadow = self.shadows.round(&known.shadow, shape, view.scale, cast);
                out.extend(shadow.map(Piece::from));
            }
            if hidden {
                out.push(cover(pixels(&real, view)));
            } else {
                glass.surface(renderer, root, at_px, view, whole, round, out);
            }
            if let Some(place) = place.take() {
                out.push(flat(&self.drop_mark, &place, view, self.look.place()));
            }
        }
        if full {
            self.layer_pieces(Layer::Top, view, out);
        }
        self.layer_pieces(Layer::Bottom, view, out);
        self.layer_pieces(Layer::Background, view, out);
    }

    /// The picture of a screen is made: programs may draw the next one. When
    /// it can be seen, `lock_shown` has to be told.
    pub fn shown(&mut self, at: usize) {
        if self.resting {
            return;
        }
        self.lock_frames(at);
        if self.asleep {
            return;
        }
        // Behind the lock screen nobody has to draw
        if !self.lock.hides() {
            self.programs_shown(at);
        }
        if let CursorImageStatus::Surface(surface) = &self.cursor {
            let output = self.output(at);
            smithay::desktop::utils::send_frames_surface_tree(
                surface,
                output,
                self.started.elapsed(),
                Some(Duration::ZERO),
                |_, _| Some(output.clone()),
            );
        }
        self.capture_shown(at);
    }

    fn programs_shown(&self, at: usize) {
        let output = self.output(at);
        // A window on two screens draws for its own one
        let here = |w: &&crate::desk::Win| w.place() == at;
        for win in self.desk.shown().filter(here) {
            let Some(known) = self.windows.get(&win.id) else {
                continue;
            };
            let time = self.started.elapsed();
            known
                .window
                .send_frame(output, time, Some(Duration::ZERO), |_, _| {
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

    /// Programs nobody sees may draw as well, but slowly: some wait for it
    /// and would hang, and could not even be closed.
    pub fn beat_unseen(&mut self) {
        if self.resting || std::mem::replace(&mut self.beating, true) {
            return;
        }
        let timer = Timer::from_duration(UNSEEN);
        let set = self.events.insert_source(timer, |_, (), state| {
            state.beating = false;
            if state.resting {
                return TimeoutAction::Drop;
            }
            let all = state.asleep || state.lock.hides();
            let time = state.started.elapsed();
            for (id, known) in &state.windows {
                let Some(win) = state.desk.get(*id) else {
                    continue;
                };
                if all || !state.desk.shown().any(|w| w.id == *id) {
                    let output = state.output(win.place());
                    let on = |_: &_, _: &_| Some(output.clone());
                    known
                        .window
                        .send_frame(output, time, Some(Duration::ZERO), on);
                }
            }
            TimeoutAction::Drop
        });
        self.beating = set.is_ok();
    }

    /// After every round of events.
    pub fn tidy(&mut self) {
        self.space.refresh();
        self.spread_dirt();
        self.popups.cleanup();
        self.check_lock();
        self.notice_under();
        self.check_awake();
        if std::mem::take(&mut self.focus_left) {
            self.end_hold();
            self.let_hold();
        }
        self.check_capture();
        self.tell();
        let _ = self.display.flush_clients();
    }
}
