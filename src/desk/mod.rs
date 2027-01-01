//! Where the windows are. Knows nothing of Wayland, so every rule here is
//! tested without a screen.
//!
//! Three rules hold throughout: a window opens where the user is, no window
//! moves because of another one, and what can be done with the keyboard can
//! be done with the mouse.

mod geometry;
mod layout;
mod moving;
mod screens;
#[cfg(test)]
mod screens_tests;
mod snap;
#[cfg(test)]
mod tests;

pub use geometry::{Edges, Rect};
pub use layout::{Wish, lay_out};
pub use moving::{Moving, Resizing};
pub use screens::{Place, Shape};
pub use snap::{Drop, Zone, drop_at};

pub type Id = u64;

pub const SPACES: usize = 9;
/// Step between windows that would open exactly on each other.
const CASCADE: f64 = 32.0;
/// No window gets smaller, whatever its program allows.
const SMALLEST: (f64, f64) = (160.0, 100.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Free,
    Snapped(Zone),
    Filled,
    Fullscreen,
}

/// The number of a screen, all of it, and where the window lay.
type Home = (u64, (Rect, Rect));

#[derive(Debug, Clone)]
pub struct Win {
    pub id: Id,
    /// Place and size when it is free, kept while it is not.
    free: Rect,
    pub mode: Mode,
    pub minimized: bool,
    /// The screen it is on.
    place: usize,
    /// Where it goes back to, once that screen is there again.
    home: Option<Home>,
    space: usize,
    /// The workspace it was on before.
    before: usize,
    /// Smallest size its program allows.
    least: (f64, f64),
    /// Its part of the width when the workspace is arranged.
    weight: f64,
    /// Its turn from the left when the workspace is arranged.
    turn: u64,
    /// Stays above its parent and is never arranged.
    dialog: bool,
}

#[derive(Debug, Clone, Copy)]
struct Space {
    /// Where halves and quarters meet, as parts of the desk.
    split: (f64, f64),
    /// Windows stand side by side instead of lying free.
    arranged: bool,
}

#[derive(Debug)]
pub struct Desk {
    /// Never empty.
    places: Vec<Place>,
    /// Screens that were there once.
    away: Vec<Place>,
    /// The last number given to a screen.
    numbers: u64,
    /// The screen the user is on.
    here: usize,
    /// The workspace to be seen, on every screen.
    current: usize,
    names: [Option<String>; SPACES],
    /// Between windows side by side, and around them.
    gap: f64,
    /// Windows stand side by side on a new screen.
    arranged: bool,
    /// From the lowest to the topmost.
    windows: Vec<Win>,
    focus: Option<Id>,
    opened: u64,
}

impl Win {
    pub fn space(&self) -> usize {
        self.space
    }

    pub fn place(&self) -> usize {
        self.place
    }
}

impl Desk {
    pub fn new(width: f64, height: f64) -> Self {
        let screen = Rect::new(0.0, 0.0, width, height);
        Self {
            places: vec![Place::new("", 0, screen, screen, false)],
            away: Vec::new(),
            numbers: 0,
            here: 0,
            current: 0,
            names: Default::default(),
            gap: 8.0,
            arranged: false,
            windows: Vec::new(),
            focus: None,
            opened: 0,
        }
    }

    pub fn set_gap(&mut self, gap: f64) {
        self.gap = gap;
    }

    fn area(&self, place: usize) -> Rect {
        self.places[place].room.grown(-self.gap)
    }

    /// The workspace a window is on.
    fn space_of(&self, win: &Win) -> &Space {
        &self.places[win.place].spaces[win.space]
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn is_arranged(&self, place: usize) -> bool {
        self.places[place].spaces[self.current].arranged
    }

    /// Lies free over the others, not in a place beside them.
    pub fn is_lifted(&self, win: &Win) -> bool {
        win.mode == Mode::Free && (win.dialog || !self.space_of(win).arranged)
    }

    pub fn focus(&self) -> Option<Id> {
        self.focus
    }

    pub fn get(&self, id: Id) -> Option<&Win> {
        self.windows.iter().find(|w| w.id == id)
    }

    fn get_mut(&mut self, id: Id) -> Option<&mut Win> {
        self.windows.iter_mut().find(|w| w.id == id)
    }

    /// The windows to be seen, from the lowest to the topmost.
    pub fn shown(&self) -> impl DoubleEndedIterator<Item = &Win> {
        let seen = |w: &&Win| w.space == self.current && !w.minimized;
        self.windows.iter().filter(seen)
    }

    /// Those of one screen.
    pub fn shown_on(&self, place: usize) -> impl DoubleEndedIterator<Item = &Win> {
        self.shown().filter(move |w| w.place == place)
    }

    fn focused_shown(&self) -> Option<&Win> {
        self.shown().find(|w| Some(w.id) == self.focus)
    }

    pub fn minimized(&self) -> impl Iterator<Item = &Win> {
        let mut away: Vec<_> = self.windows.iter().filter(|w| w.minimized).collect();
        away.sort_by_key(|w| w.turn);
        away.into_iter()
    }

    // ---- Opening and closing -------------------------------------------------

    /// A new window: on the workspace the user is on, in the middle, on top.
    pub fn open(&mut self, id: Id, size: (f64, f64), parent: Option<Id>) {
        let parent = parent.and_then(|p| self.get(p)).cloned();
        let place = parent.as_ref().map_or(self.here, |p| p.place);
        let area = self.area(place);
        let (w, h) = (size.0.min(area.w), size.1.min(area.h));
        let around = parent.as_ref().map_or(area, |p| self.rect(p));
        let mut free = Rect::new(
            (around.x + (around.w - w) / 2.0).round(),
            (around.y + (around.h - h) / 2.0).round(),
            w,
            h,
        );
        let taken = |free: &Rect| {
            let mut all = self.shown_on(place);
            all.any(|o| (o.free.x - free.x).abs() < 8.0 && (o.free.y - free.y).abs() < 8.0)
        };
        while parent.is_none() && taken(&free) {
            free.x += CASCADE;
            free.y += CASCADE;
            if free.right() > area.right() || free.bottom() > area.bottom() {
                // Whole on the desk rather than in the row
                free.x = free.x.min(area.right() - w).max(area.x);
                free.y = free.y.min(area.bottom() - h).max(area.y);
                break;
            }
        }
        self.opened += 1;
        self.windows.push(Win {
            id,
            free,
            mode: Mode::Free,
            minimized: false,
            place,
            home: None,
            space: parent.as_ref().map_or(self.current(), |p| p.space),
            before: self.current(),
            least: SMALLEST,
            weight: 1.0,
            turn: self.opened,
            dialog: parent.is_some(),
        });
        self.focus = Some(id);
    }

    /// A new window lets `busy` keep the keys and lies right below it. Only
    /// if that one is to be seen.
    pub fn step_back(&mut self, id: Id, busy: Id) -> bool {
        let is = |w: &Win, id| w.id == id;
        if id == busy || !self.shown().any(|w| is(w, busy)) {
            return false;
        }
        let Some(from) = self.windows.iter().position(|w| is(w, id)) else {
            return false;
        };
        let win = self.windows.remove(from);
        let to = self.windows.iter().position(|w| is(w, busy));
        self.windows.insert(to.unwrap_or(from), win);
        self.focus = Some(busy);
        true
    }

    pub fn close(&mut self, id: Id) {
        let place = self.get(id).map_or(self.here, |w| w.place);
        self.windows.retain(|w| w.id != id);
        if self.focus == Some(id) {
            self.focus_top(place);
        }
    }

    pub fn set_least(&mut self, id: Id, least: (f64, f64)) {
        if let Some(win) = self.get_mut(id) {
            win.least = (least.0.max(SMALLEST.0), least.1.max(SMALLEST.1));
        }
    }

    /// The program took another size than it was offered.
    pub fn took(&mut self, id: Id, size: (f64, f64)) {
        let column = self.get(id).is_some_and(|w| self.is_column(w));
        if let Some(win) = self.get_mut(id)
            && win.mode == Mode::Free
            && !column
        {
            (win.free.w, win.free.h) = size;
        }
    }

    // ---- Focus and workspaces ------------------------------------------------

    /// The keys go to the topmost window of a screen.
    fn focus_top(&mut self, place: usize) {
        let top = self.shown_on(place).next_back().map(|w| w.id);
        self.focus = top;
    }

    /// Take a window to the front, from wherever it is.
    pub fn raise(&mut self, id: Id) {
        let Some(at) = self.windows.iter().position(|w| w.id == id) else {
            return;
        };
        let mut win = self.windows.remove(at);
        win.minimized = false;
        (self.here, self.current) = (win.place, win.space);
        self.windows.push(win);
        self.focus = Some(id);
    }

    /// The window used longest ago comes to the front.
    pub fn next(&mut self) {
        let next = self.shown().next().map(|w| w.id);
        if let Some(id) = next {
            self.raise(id);
        }
    }

    /// Show another workspace.
    pub fn go_to(&mut self, space: usize) {
        if space < SPACES {
            self.current = space;
            self.focus_top(self.here);
        }
    }

    /// Send a window to a workspace. The user stays.
    pub fn send(&mut self, id: Id, space: usize) {
        if space < SPACES
            && let Some(win) = self.get_mut(id)
        {
            (win.before, win.space) = (win.space, space);
            win.minimized = false;
            let place = win.place;
            self.focus_top(place);
        }
    }

    pub fn name(&self, space: usize) -> Option<&String> {
        self.names.get(space)?.as_ref()
    }

    pub fn set_name(&mut self, space: usize, name: Option<String>) {
        if let Some(slot) = self.names.get_mut(space) {
            *slot = name;
        }
    }

    /// The workspaces in use and an empty one after them.
    pub fn used(&self) -> usize {
        let named = (0..SPACES).filter(|s| self.names[*s].is_some());
        let last = self.windows.iter().map(|w| w.space).chain(named);
        (last.chain([self.current]).max().unwrap_or(0) + 2).min(SPACES)
    }

    pub fn windows(&self) -> &[Win] {
        &self.windows
    }

    /// Windows sent to a workspace were meant to be put out of sight.
    pub fn minimize_all_on(&mut self, space: usize) {
        let on = |w: &&mut Win| w.space == space;
        for win in self.windows.iter_mut().filter(on) {
            (win.space, win.minimized) = (win.before, true);
        }
        self.focus_top(self.here);
    }

    // ---- Places --------------------------------------------------------------

    pub fn minimize(&mut self, id: Id) {
        if let Some(win) = self.get_mut(id) {
            win.minimized = true;
            let place = win.place;
            self.focus_top(place);
        }
    }

    /// Fill the desk, or go back to where it was.
    pub fn toggle_fill(&mut self, id: Id) {
        self.toggle(id, Mode::Filled);
    }

    pub fn toggle_fullscreen(&mut self, id: Id) {
        self.toggle(id, Mode::Fullscreen);
    }

    fn toggle(&mut self, id: Id, mode: Mode) {
        if let Some(win) = self.get_mut(id) {
            win.mode = if win.mode == mode { Mode::Free } else { mode };
            self.raise(id);
        }
    }

    pub fn set_mode(&mut self, id: Id, mode: Mode) {
        if let Some(win) = self.get_mut(id) {
            win.mode = mode;
        }
    }

    /// Whether a window has `mode` and so can leave it. At a side it stays,
    /// whatever its program no longer wants.
    pub fn has_mode(&self, id: Id, mode: Mode) -> bool {
        self.get(id).is_some_and(|win| win.mode == mode)
    }

    /// On every workspace of every screen, also of those still to come.
    pub fn arrange_all(&mut self, on: bool) {
        self.arranged = on;
        for place in self.places.iter_mut().chain(&mut self.away) {
            for space in &mut place.spaces {
                space.arranged = on;
            }
        }
        for win in self.windows.iter_mut().filter(|_| on) {
            if matches!(win.mode, Mode::Snapped(_)) {
                win.mode = Mode::Free;
            }
        }
    }

    pub fn toggle_arranged(&mut self) {
        let (here, current) = (self.here, self.current());
        let space = &mut self.places[here].spaces[current];
        space.arranged = !space.arranged;
        if space.arranged {
            // Windows at a side stand in the row like all others
            let at_side = |w: &&mut Win| matches!(w.mode, Mode::Snapped(_));
            let mut all = self.windows.iter_mut();
            while let Some(win) = all.find(|w| w.place == here && w.space == current && at_side(w))
            {
                win.mode = Mode::Free;
            }
        }
    }

    /// Whether the window stands in a column.
    fn is_column(&self, win: &Win) -> bool {
        win.mode == Mode::Free && !win.minimized && !win.dialog && self.space_of(win).arranged
    }

    /// Where a window dropped now would go.
    pub fn place_of(&self, place: usize, drop: Drop) -> Rect {
        let on = &self.places[place];
        match drop {
            Drop::Fill => self.area(place),
            Drop::Zone(zone) => {
                let split = on.spaces[self.current].split;
                zone.rect(&self.area(place), split, self.gap)
            }
        }
    }

    /// The columns of the workspace of a window from left to right.
    fn columns(&self, of: &Win) -> Vec<&Win> {
        let here = |w: &&Win| w.place == of.place && w.space == of.space && self.is_column(w);
        let mut all: Vec<_> = self.windows.iter().filter(here).collect();
        all.sort_by_key(|w| w.turn);
        all
    }

    /// Where a window is now.
    pub fn rect(&self, win: &Win) -> Rect {
        let area = self.area(win.place);
        match win.mode {
            Mode::Fullscreen => self.places[win.place].screen,
            Mode::Filled => area,
            Mode::Snapped(zone) => zone.rect(&area, self.space_of(win).split, self.gap),
            Mode::Free if self.is_column(win) => self.column(win, &area),
            Mode::Free => win.free,
        }
    }

    fn column(&self, win: &Win, area: &Rect) -> Rect {
        let all = self.columns(win);
        let sum: f64 = all.iter().map(|w| w.weight).sum();
        let room = area.w - self.gap * (all.len() as f64 - 1.0);
        let mut x = area.x;
        for one in all {
            let w = room * one.weight / sum;
            if one.id == win.id {
                let left = x.round();
                return Rect::new(left, area.y, (x + w).round() - left, area.h);
            }
            x += w + self.gap;
        }
        *area
    }

    /// The topmost window at a point and which of its edges.
    pub fn at(&self, x: f64, y: f64) -> Option<(Id, Edges)> {
        self.shown().rev().find_map(|win| {
            let rect = self.rect(win);
            // A window that fills the desk is not pulled larger
            let edges = if matches!(win.mode, Mode::Filled | Mode::Fullscreen) {
                Edges::default()
            } else {
                Edges::at(&rect, x, y)
            };
            (edges.any() || rect.contains(x, y)).then_some((win.id, edges))
        })
    }

    /// With the arrow keys: to a side, further out to a quarter or all of
    /// the desk, on to the next screen, and back.
    pub fn push(&mut self, id: Id, dx: i32, dy: i32) {
        use Zone::{BottomLeft, BottomRight, Left, Right, TopLeft, TopRight};
        if self.push_over(id, dx) {
            return self.raise(id);
        }
        let Some(win) = self.get(id) else { return };
        let to = match (win.mode, dx, dy) {
            (Mode::Snapped(Right | TopRight | BottomRight), -1, _)
            | (Mode::Snapped(Left | TopLeft | BottomLeft), 1, _) => Mode::Free,
            (Mode::Snapped(Left), _, -1) => Mode::Snapped(TopLeft),
            (Mode::Snapped(Left), _, 1) => Mode::Snapped(BottomLeft),
            (Mode::Snapped(Right), _, -1) => Mode::Snapped(TopRight),
            (Mode::Snapped(Right), _, 1) => Mode::Snapped(BottomRight),
            (Mode::Snapped(TopLeft), _, 1) | (Mode::Snapped(BottomLeft), _, -1) => {
                Mode::Snapped(Left)
            }
            (Mode::Snapped(TopRight), _, 1) | (Mode::Snapped(BottomRight), _, -1) => {
                Mode::Snapped(Right)
            }
            (_, -1, _) => Mode::Snapped(Left),
            (_, 1, _) => Mode::Snapped(Right),
            (Mode::Free, _, -1) => Mode::Filled,
            (Mode::Filled | Mode::Fullscreen, _, 1) => Mode::Free,
            (mode, ..) => mode,
        };
        self.set_mode(id, to);
        self.raise(id);
    }
}
