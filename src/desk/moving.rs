//! Windows in the hand of the user: moving and resizing.

use super::{Desk, Drop, Edges, Id, Mode, Rect, drop_at};

/// How far the pointer goes before a held window comes loose, so that a
/// click does not move it.
const LOOSE: f64 = 6.0;
/// The least part of the desk on either side of where halves meet.
const LEAST_PART: f64 = 0.15;

/// A window being moved.
#[derive(Debug, Clone)]
pub struct Moving {
    pub id: Id,
    from: (f64, f64),
    /// Where the pointer holds the window, as part of its width, and how
    /// far below its top.
    grip: (f64, f64),
    loose: bool,
}

/// A window being resized, with everything as it was at the start.
#[derive(Debug, Clone)]
pub struct Resizing {
    pub id: Id,
    pub edges: Edges,
    from: (f64, f64),
    rect: Rect,
    split: (f64, f64),
    /// Weights of the window and its neighbour, with their ids and the
    /// width of both.
    pair: Option<[(Id, f64); 2]>,
    /// Pixels for a weight of one.
    unit: f64,
}

impl Desk {
    pub fn begin_move(&self, id: Id, x: f64, y: f64) -> Option<Moving> {
        let rect = self.rect(self.get(id)?);
        Some(Moving {
            id,
            from: (x, y),
            grip: (((x - rect.x) / rect.w).clamp(0.0, 1.0), y - rect.y),
            loose: false,
        })
    }

    /// The pointer moved. Gives where the window would go if dropped now.
    pub fn move_to(&mut self, held: &mut Moving, x: f64, y: f64) -> Option<Drop> {
        if !held.loose {
            let (dx, dy) = (x - held.from.0, y - held.from.1);
            if dx.hypot(dy) < LOOSE {
                return None;
            }
            held.loose = true;
        }
        // The window belongs to the screen the pointer is on
        let place = self.place_at(x, y);
        self.move_over(held.id, place);
        let column = self.get(held.id).is_some_and(|w| self.is_column(w));
        if column {
            self.change_turn(held.id, x);
            return None;
        }
        let (screen, top) = (self.places[place].screen, self.places[place].room.y);
        let win = self.get_mut(held.id)?;
        // Taken from its place it gets back its own size, under the pointer
        win.mode = Mode::Free;
        win.free.x = (x - held.grip.0 * win.free.w).round();
        let below = held.grip.1.min(win.free.h - 8.0);
        win.free.y = (y - below).round().max(top);
        drop_at(&screen, x, y)
    }

    pub fn drop(&mut self, held: &Moving, x: f64, y: f64) {
        let column = self.get(held.id).is_some_and(|w| self.is_column(w));
        if !held.loose || column {
            return;
        }
        match drop_at(&self.places[self.place_at(x, y)].screen, x, y) {
            Some(Drop::Zone(zone)) => self.set_mode(held.id, Mode::Snapped(zone)),
            Some(Drop::Fill) => self.set_mode(held.id, Mode::Filled),
            None => {}
        }
    }

    /// A held column changes places with the one under the pointer.
    fn change_turn(&mut self, id: Id, x: f64) {
        let Some(win) = self.get(id) else { return };
        let under = self.columns(win).into_iter().find(|w| {
            let rect = self.rect(w);
            x >= rect.x && x < rect.right()
        });
        let Some((other, turn)) = under.map(|w| (w.id, w.turn)) else {
            return;
        };
        let Some(own) = self.get(id).map(|w| w.turn) else {
            return;
        };
        if other != id {
            for (id, turn) in [(id, turn), (other, own)] {
                if let Some(win) = self.get_mut(id) {
                    win.turn = turn;
                }
            }
        }
    }

    pub fn begin_resize(&self, id: Id, edges: Edges, x: f64, y: f64) -> Option<Resizing> {
        let win = self.get(id)?;
        let mut pair = None;
        let mut unit = 1.0;
        if self.is_column(win) {
            let all = self.columns(win);
            let at = all.iter().position(|w| w.id == id)?;
            let next = if edges.left {
                at.checked_sub(1)
            } else {
                Some(at + 1)
            };
            let next = next.and_then(|n| all.get(n));
            pair = next.map(|n| [(id, win.weight), (n.id, n.weight)]);
            unit = self.rect(win).w / win.weight;
        }
        Some(Resizing {
            id,
            edges,
            from: (x, y),
            rect: self.rect(win),
            split: self.space_of(win).split,
            pair,
            unit,
        })
    }

    pub fn resize_to(&mut self, held: &Resizing, x: f64, y: f64) {
        let (dx, dy) = (x - held.from.0, y - held.from.1);
        let Some(win) = self.get(held.id) else { return };
        match win.mode {
            Mode::Snapped(zone) => {
                // The place where they meet moves, so the neighbour gives way
                let (area, place, space) = (self.area(win.place), win.place, win.space);
                let across = if zone.is_left() {
                    held.edges.right
                } else {
                    held.edges.left
                };
                let along = if zone.is_top() {
                    held.edges.bottom
                } else {
                    held.edges.top
                };
                let least = self.least_parts(place, space, &area);
                let part = |from: f64, by: f64, [low, high]: [f64; 2]| {
                    // When both sides need more than there is, the first wins
                    (from + by).min(1.0 - high).max(low)
                };
                let split = &mut self.places[place].spaces[space].split;
                if across {
                    split.0 = part(held.split.0, dx / area.w, least[0]);
                }
                if along && !zone.is_half() {
                    split.1 = part(held.split.1, dy / area.h, least[1]);
                }
            }
            Mode::Free if self.is_column(win) => self.resize_column(held, dx),
            Mode::Free => {
                let (least, top) = (win.least, self.places[win.place].room.y);
                let from = held.rect;
                let mut to = from;
                if held.edges.right {
                    to.w = (from.w + dx).max(least.0).round();
                }
                if held.edges.bottom {
                    to.h = (from.h + dy).max(least.1).round();
                }
                if held.edges.left {
                    to.w = (from.w - dx).max(least.0).round();
                    to.x = from.right() - to.w;
                }
                if held.edges.top {
                    let most = from.bottom() - top;
                    to.h = (from.h - dy).max(least.1).min(most).round();
                    to.y = from.bottom() - to.h;
                }
                if let Some(win) = self.get_mut(held.id) {
                    win.free = to;
                }
            }
            Mode::Filled | Mode::Fullscreen => {}
        }
    }

    /// The least parts of the desk that the windows at its sides need: left
    /// and right, top and bottom.
    fn least_parts(&self, place: usize, space: usize, area: &Rect) -> [[f64; 2]; 2] {
        let mut out = [[LEAST_PART; 2]; 2];
        let on = |w: &&super::Win| w.place == place && w.space == space;
        for win in self.windows.iter().filter(on) {
            let Mode::Snapped(zone) = win.mode else {
                continue;
            };
            let (w, h) = (win.least.0 + self.gap / 2.0, win.least.1 + self.gap / 2.0);
            let across = &mut out[0][usize::from(!zone.is_left())];
            *across = across.max(w / area.w);
            if !zone.is_half() {
                let along = &mut out[1][usize::from(!zone.is_top())];
                *along = along.max(h / area.h);
            }
        }
        out
    }

    /// What one column gains the next one loses; all others stay.
    fn resize_column(&mut self, held: &Resizing, dx: f64) {
        let Some([own, next]) = held.pair else { return };
        let by = if held.edges.left { -dx } else { dx };
        if !held.edges.left && !held.edges.right {
            return;
        }
        let least = |id| self.get(id).map_or(0.0, |w| w.least.0) / held.unit;
        let both = own.1 + next.1;
        let (low, high) = (least(own.0), both - least(next.0));
        if low >= high {
            return;
        }
        let weight = (own.1 + by / held.unit).clamp(low, high);
        for (id, weight) in [(own.0, weight), (next.0, both - weight)] {
            if let Some(win) = self.get_mut(id) {
                win.weight = weight;
            }
        }
    }

    /// Wider or narrower with the keyboard.
    /// Move a free window a little, as its program asked: it changed its
    /// size and wants to stay around the same middle.
    pub fn shift(&mut self, id: Id, dx: f64, dy: f64) {
        let Some(win) = self.get(id).filter(|w| w.mode == Mode::Free) else {
            return;
        };
        let (area, mut free, column) = (self.area(win.place), win.free, self.is_column(win));
        if column || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        // Its title bar stays in reach
        free.x = (free.x + dx).round().min(area.right() - free.w).max(area.x);
        free.y = (free.y + dy)
            .round()
            .min(area.bottom() - free.h)
            .max(area.y);
        if let Some(win) = self.get_mut(id) {
            win.free = free;
        }
    }

    pub fn widen(&mut self, id: Id, part: f64) {
        let Some(win) = self.get(id) else { return };
        let left = match win.mode {
            Mode::Snapped(zone) => !zone.is_left(),
            _ => self.is_column(win) && self.columns(win).last().is_some_and(|w| w.id == id),
        };
        let edges = Edges {
            left,
            right: !left,
            ..Edges::default()
        };
        let by = self.area(win.place).w * part;
        if let Some(held) = self.begin_resize(id, edges, 0.0, 0.0) {
            self.resize_to(&held, if left { -by } else { by }, 0.0);
        }
    }
}
