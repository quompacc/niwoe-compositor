//! What the compositor draws over the windows: the buttons that appear at
//! the upper edge of a window, the place a held window would take, and the
//! row of minimised windows.
//!
//! No title bar: the content has the window to itself until the pointer
//! asks for the buttons.

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::utils::Transform;

use crate::desk::{Desk, Edges, GAP, Id, Rect};
use crate::paint::{Canvas, FINE};
use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// Holds the window for moving.
    Grip,
    Minimize,
    Fill,
    Close,
}

const BUTTONS: [Button; 4] = [Button::Grip, Button::Minimize, Button::Fill, Button::Close];
const BUTTON: (f64, f64) = (38.0, 32.0);
/// Between the buttons and the corner of the window.
const INSET: f64 = 8.0;
/// This near to the upper edge the buttons appear …
const REVEAL: f64 = 10.0;
/// … and this far from it they go.
const LEAVE: f64 = 56.0;

const CHIP: (f64, f64) = (56.0, 34.0);

/// What the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Button(Id, Button),
    /// A minimised window.
    Chip(Id),
    Edge(Id, Edges),
    Window(Id),
}

#[derive(Default)]
pub struct Hud {
    /// The window whose buttons are shown.
    pub over: Option<Id>,
    hot: Option<Target>,
    bar: Option<(Option<Button>, bool, MemoryRenderBuffer)>,
    chips: Option<(usize, Option<usize>, MemoryRenderBuffer)>,
}

pub fn bar_rect(window: &Rect) -> Rect {
    let w = BUTTON.0 * BUTTONS.len() as f64;
    // A window smaller than the bar still shows its closing button
    let x = window.right() - w - INSET;
    Rect::new(x, window.y + INSET, w, BUTTON.1)
}

pub fn chips_rect(desk: &Desk) -> Option<Rect> {
    let count = desk.minimized().count() as f64;
    let screen = desk.screen();
    let w = count * CHIP.0;
    let x = (screen.x + (screen.w - w) / 2.0).round();
    (count > 0.0).then(|| Rect::new(x, screen.bottom() - CHIP.1 - GAP, w, CHIP.1))
}

impl Hud {
    /// Find what is under the pointer, and show or hide the buttons.
    pub fn follow(&mut self, desk: &Desk, x: f64, y: f64) -> Option<Target> {
        let found = self.find(desk, x, y);
        self.hot = found;
        found
    }

    fn find(&mut self, desk: &Desk, x: f64, y: f64) -> Option<Target> {
        if let Some(rect) = chips_rect(desk).filter(|r| r.contains(x, y)) {
            let at = ((x - rect.x) / CHIP.0) as usize;
            return desk.minimized().nth(at).map(|w| Target::Chip(w.id));
        }
        let Some((id, edges)) = desk.at(x, y) else {
            self.over = None;
            return None;
        };
        let rect = desk.get(id).map(|w| desk.rect(w))?;
        let below = y - rect.y;
        let near = if self.over == Some(id) { LEAVE } else { REVEAL };
        self.over = (below < near).then_some(id);
        if edges.any() {
            return Some(Target::Edge(id, edges));
        }
        let bar = bar_rect(&rect);
        if self.over.is_some() && bar.contains(x, y) {
            let at = ((x - bar.x) / BUTTON.0) as usize;
            return Some(Target::Button(id, BUTTONS[at.min(BUTTONS.len() - 1)]));
        }
        Some(Target::Window(id))
    }

    /// The picture of the buttons. `filled` changes the one in the middle.
    pub fn bar(&mut self, filled: bool) -> &MemoryRenderBuffer {
        let hot = match self.hot {
            Some(Target::Button(_, button)) => Some(button),
            _ => None,
        };
        let known = self.bar.take().filter(|b| b.0 == hot && b.1 == filled);
        let bar = known.unwrap_or_else(|| (hot, filled, draw_bar(hot, filled)));
        &self.bar.insert(bar).2
    }

    pub fn chips(&mut self, desk: &Desk) -> &MemoryRenderBuffer {
        let count = desk.minimized().count();
        let hot = match self.hot {
            Some(Target::Chip(id)) => desk.minimized().position(|w| w.id == id),
            _ => None,
        };
        let known = self.chips.take().filter(|c| c.0 == count && c.1 == hot);
        let chips = known.unwrap_or_else(|| (count, hot, draw_chips(count, hot)));
        &self.chips.insert(chips).2
    }
}

fn buffer(canvas: &Canvas) -> MemoryRenderBuffer {
    MemoryRenderBuffer::from_slice(
        &canvas.bytes(),
        Fourcc::Argb8888,
        (canvas.width, canvas.height),
        FINE,
        Transform::Normal,
        None,
    )
}

fn draw_bar(hot: Option<Button>, filled: bool) -> MemoryRenderBuffer {
    let (w, h) = (BUTTON.0 as f32, BUTTON.1 as f32);
    let all = w * BUTTONS.len() as f32;
    let mut c = Canvas::new(all.into(), h.into());
    c.panel([0.0, 0.0, all, h], 10.0, theme::INACTIVE);
    c.panel([1.0, 1.0, all - 2.0, h - 2.0], 9.0, theme::PANEL);
    for (n, button) in BUTTONS.into_iter().enumerate() {
        let x = n as f32 * w;
        if hot == Some(button) {
            c.panel([x + 3.0, 3.0, w - 6.0, h - 6.0], 7.0, theme::HOVER);
        }
        let (mx, my, ink) = (x + w / 2.0, h / 2.0, theme::TEXT);
        match button {
            Button::Grip => {
                for (dx, dy) in [(-4.0, -4.0), (4.0, -4.0), (-4.0, 4.0), (4.0, 4.0)] {
                    let at = (mx + dx, my + dy);
                    c.line(at, at, 3.0, ink);
                }
            }
            Button::Minimize => c.line((mx - 5.0, my + 4.0), (mx + 5.0, my + 4.0), 1.6, ink),
            Button::Fill if filled => {
                c.frame([mx - 5.5, my - 2.5, 8.0, 8.0], 1.4, ink);
                c.line((mx - 2.0, my - 5.5), (mx + 5.5, my - 5.5), 1.4, ink);
                c.line((mx + 5.5, my - 5.5), (mx + 5.5, my + 2.0), 1.4, ink);
            }
            Button::Fill => c.frame([mx - 5.0, my - 5.0, 10.0, 10.0], 1.6, ink),
            Button::Close => {
                c.line((mx - 5.0, my - 5.0), (mx + 5.0, my + 5.0), 1.6, ink);
                c.line((mx + 5.0, my - 5.0), (mx - 5.0, my + 5.0), 1.6, ink);
            }
        }
    }
    buffer(&c)
}

fn draw_chips(count: usize, hot: Option<usize>) -> MemoryRenderBuffer {
    let (w, h) = (CHIP.0 as f32, CHIP.1 as f32);
    let all = w * count as f32;
    let mut c = Canvas::new(all.into(), h.into());
    c.panel([0.0, 0.0, all, h], 10.0, theme::INACTIVE);
    c.panel([1.0, 1.0, all - 2.0, h - 2.0], 9.0, theme::PANEL);
    for n in 0..count {
        let x = n as f32 * w;
        if hot == Some(n) {
            c.panel([x + 3.0, 3.0, w - 6.0, h - 6.0], 7.0, theme::HOVER);
        }
        let (mx, my) = (x + w / 2.0, h / 2.0);
        c.frame([mx - 9.0, my - 6.0, 18.0, 12.0], 1.6, theme::TEXT);
        c.line((mx - 9.0, my - 3.0), (mx + 9.0, my - 3.0), 1.6, theme::TEXT);
    }
    buffer(&c)
}
