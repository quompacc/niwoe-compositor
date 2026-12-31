//! What the compositor draws over the windows: the buttons that appear at
//! the upper edge of a window, and the row of minimised windows while no
//! bar of the shell shows them.
//!
//! No title bar: the content has the window to itself until the pointer
//! asks for the buttons. Programs that draw buttons of their own get none
//! from here, or there would be two sets on each other.

use niwoe_scene::draw;
use niwoe_scene::kit::{self, Rect as Cell};
use niwoe_scene::window;
use niwoe_tokens::Palette;
use niwoe_ui::effect::Symbol;

use crate::desk::{Desk, Edges, Id, Rect};
use crate::paint::{self, BAR, Picture};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// Holds the window for moving.
    Grip,
    /// One that the windows of our programs have as well.
    Own(window::Button),
}

const BUTTONS: [Button; 4] = [
    Button::Grip,
    Button::Own(window::Button::Minimize),
    Button::Own(window::Button::Fill),
    Button::Own(window::Button::Close),
];
/// This near to the upper edge the buttons appear …
const REVEAL: f64 = 10.0;
/// … and this far below them they go.
const LEAVE: f64 = 12.0;

/// What the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Button(Id, Button),
    /// The bar beside its buttons.
    Bar(Id),
    /// A minimised window.
    Chip(Id),
    Edge(Id, Edges),
    Window(Id),
}

/// What a picture shows; with another one it is drawn anew.
#[derive(Clone, Copy, PartialEq)]
struct BarFace {
    hot: Option<Button>,
    pressed: bool,
    filled: bool,
    scale: f64,
}

/// Minimised windows, the one under the pointer, the scale.
type ChipsFace = (usize, Option<usize>, f64);

#[derive(Default)]
pub struct Hud {
    /// The window whose buttons are shown.
    pub over: Option<Id>,
    /// The button held down. It acts when it is released on the same place.
    pub pressed: Option<(Id, Button)>,
    hot: Option<Target>,
    bar: Option<(BarFace, Picture)>,
    chips: Option<(ChipsFace, Picture)>,
}

/// The size of a bar with so many buttons.
fn bar_size(count: usize) -> (f64, f64) {
    let w = 2 * BAR.end + count as i32 * BAR.button;
    (w.into(), BAR.height.into())
}

/// Which of the buttons is at `x`, `y` from the corner of its bar.
fn button_at(count: usize, x: f64, y: f64) -> Option<usize> {
    (0..count).find(|n| button_box(*n).contains(x, y))
}

fn button_box(n: usize) -> Cell {
    let size = BAR.button as f32;
    let x = BAR.end as f32 + n as f32 * size;
    Cell::new(x, (BAR.height as f32 - size) / 2.0, size, size)
}

/// In the corner of the window, where the file manager has its buttons.
pub fn bar_rect(window: &Rect) -> Rect {
    let (w, h) = bar_size(BUTTONS.len());
    // In a window smaller than the bar the closing button stays in reach
    Rect::new(window.right() - w, window.y, w, h)
}

pub fn chips_rect(desk: &Desk) -> Option<Rect> {
    let count = desk.minimized().count();
    let on = &desk.places()[desk.here()];
    let room = on.room;
    let (w, h) = bar_size(count);
    let x = (room.x + (room.w - w) / 2.0).round();
    let y = room.bottom() - h;
    // The taskbar of the shell shows them already, also when it is on another
    // screen than the user is.
    let bare = desk.places().iter().all(|p| p.room == p.screen);
    (count > 0 && bare).then(|| Rect::new(x, y, w, h))
}

impl Hud {
    /// Everything is drawn anew, for another look.
    pub fn forget(&mut self) {
        (self.bar, self.chips) = (None, None);
    }

    /// The pointer is on something else.
    pub fn leave(&mut self) {
        (self.over, self.hot) = (None, None);
    }

    /// Find what is under the pointer, and show or hide the buttons.
    /// `bare` tells whether a window has no buttons of its own.
    pub fn follow(
        &mut self,
        desk: &Desk,
        x: f64,
        y: f64,
        bare: impl Fn(Id) -> bool,
    ) -> Option<Target> {
        self.hot = self.find(desk, x, y, bare);
        self.hot
    }

    fn find(&mut self, desk: &Desk, x: f64, y: f64, bare: impl Fn(Id) -> bool) -> Option<Target> {
        if let Some(rect) = chips_rect(desk).filter(|r| r.contains(x, y)) {
            self.over = None;
            let at = button_at(desk.minimized().count(), x - rect.x, y - rect.y)?;
            return desk.minimized().nth(at).map(|w| Target::Chip(w.id));
        }
        let Some((id, edges)) = desk.at(x, y) else {
            self.over = None;
            return None;
        };
        let rect = desk.get(id).map(|w| desk.rect(w))?;
        let bar = bar_rect(&rect);
        let near = if self.over == Some(id) {
            bar.bottom() + LEAVE
        } else {
            rect.y + REVEAL
        };
        self.over = (y < near && bare(id)).then_some(id);
        if edges.any() {
            return Some(Target::Edge(id, edges));
        }
        if self.over.is_some() && bar.contains(x, y) {
            let at = button_at(BUTTONS.len(), x - bar.x, y - bar.y);
            return Some(at.map_or(Target::Bar(id), |at| Target::Button(id, BUTTONS[at])));
        }
        Some(Target::Window(id))
    }

    /// The picture of the buttons. `filled` changes the one in the middle.
    pub fn bar(&mut self, p: Palette, filled: bool, scale: f64) -> &Picture {
        let hot = match self.hot {
            Some(Target::Button(id, button)) => Some((id, button)),
            _ => None,
        };
        let face = BarFace {
            hot: hot.map(|h| h.1),
            pressed: hot.is_some() && hot == self.pressed,
            filled,
            scale,
        };
        let known = self.bar.take().filter(|b| b.0 == face);
        let bar = known.unwrap_or_else(|| (face, draw_bar(p, face)));
        &self.bar.insert(bar).1
    }

    pub fn chips(&mut self, p: Palette, desk: &Desk, scale: f64) -> &Picture {
        let count = desk.minimized().count();
        let hot = match self.hot {
            Some(Target::Chip(id)) => desk.minimized().position(|w| w.id == id),
            _ => None,
        };
        let face = (count, hot, scale);
        let known = self.chips.take().filter(|c| c.0 == face);
        let chips = known.unwrap_or_else(|| (face, draw_chips(p, count, hot, scale)));
        &self.chips.insert(chips).1
    }
}

fn draw_bar(p: Palette, face: BarFace) -> Picture {
    let (w, h) = bar_size(BUTTONS.len());
    Picture::new((w, h), face.scale, |out| {
        paint::ground(out, p, w, h);
        for (n, button) in BUTTONS.into_iter().enumerate() {
            let r = button_box(n);
            let hot = face.hot == Some(button);
            if let Some(fill) = kit::state_fill(p, false, hot, hot && face.pressed) {
                kit::round_fill(out, r, BAR.radius as f32, fill);
            }
            sign(out, p, button, &r, face.filled);
        }
    })
}

fn sign(out: &mut tiny_skia::PixmapMut, p: Palette, button: Button, r: &Cell, filled: bool) {
    let Button::Own(button) = button else {
        for (dx, dy) in [(-3.0, -3.0), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)] {
            let dot = Cell::new(r.x + r.w / 2.0 + dx - 1.0, r.middle() + dy - 1.0, 2.0, 2.0);
            kit::round_fill(out, dot, 1.0, p.text_dim);
        }
        return;
    };
    let x = r.x + (r.w - BAR.icon as f32) / 2.0;
    draw::symbol(out, button.symbol(filled), p.text, BAR.icon, x, r.middle());
}

fn draw_chips(p: Palette, count: usize, hot: Option<usize>, scale: f64) -> Picture {
    let (w, h) = bar_size(count);
    Picture::new((w, h), scale, |out| {
        paint::ground(out, p, w, h);
        for n in 0..count {
            let r = button_box(n);
            if let Some(fill) = kit::state_fill(p, false, hot == Some(n), false) {
                kit::round_fill(out, r, BAR.radius as f32, fill);
            }
            let x = r.x + (r.w - BAR.icon as f32) / 2.0;
            draw::symbol(out, Symbol::Window, p.text, BAR.icon, x, r.middle());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_on_any_screen_shows_the_minimised_ones() {
        let mut desk = Desk::new(1.0, 1.0);
        let left = Rect::new(0.0, 0.0, 1600.0, 900.0);
        let right = Rect::new(1600.0, 0.0, 1600.0, 900.0);
        let with_bar = Rect::new(1600.0, 0.0, 1600.0, 860.0);
        desk.set_screens(&[("a".into(), left, left), ("b".into(), right, right)]);
        desk.open(1, (600.0, 400.0), None);
        assert!(chips_rect(&desk).is_none());
        desk.minimize(1);
        assert!(chips_rect(&desk).is_some());
        desk.set_screens(&[("a".into(), left, left), ("b".into(), right, with_bar)]);
        for here in [0, 1] {
            desk.be_on(here);
            assert!(chips_rect(&desk).is_none());
        }
    }
}
