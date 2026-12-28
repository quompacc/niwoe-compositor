//! Where the windows are. Knows nothing of Wayland, so every rule here is
//! tested without a screen.
//!
//! Three rules hold throughout: a window opens where the user is, no window
//! moves because of another one, and what can be done with the keyboard can
//! be done with the mouse.

mod geometry;
mod moving;
mod snap;
#[cfg(test)]
mod tests;

pub use geometry::{Edges, Rect};
pub use moving::{Moving, Resizing};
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

#[derive(Debug, Clone)]
pub struct Win {
    pub id: Id,
    /// Place and size when it is free, kept while it is not.
    free: Rect,
    pub mode: Mode,
    pub minimized: bool,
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
    screen: Rect,
    /// The screen without what the bars of the shell take.
    room: Rect,
    /// Between windows side by side, and around them.
    gap: f64,
    /// From the lowest to the topmost.
    windows: Vec<Win>,
    spaces: [Space; SPACES],
    names: [Option<String>; SPACES],
    current: usize,
    focus: Option<Id>,
    opened: u64,
}

impl Win {
    pub fn space(&self) -> usize {
        self.space
    }
}

impl Desk {
    pub fn new(width: f64, height: f64) -> Self {
        let space = Space {
            split: (0.5, 0.5),
            arranged: false,
        };
        Self {
            screen: Rect::new(0.0, 0.0, width, height),
            room: Rect::new(0.0, 0.0, width, height),
            gap: 8.0,
            windows: Vec::new(),
            spaces: [space; SPACES],
            names: Default::default(),
            current: 0,
            focus: None,
            opened: 0,
        }
    }

    /// `room` is what the bars of the shell leave of the screen.
    pub fn set_screen(&mut self, screen: Rect, room: Rect) {
        (self.screen, self.room) = (screen, room);
        // Something of each window has to stay in reach
        for win in &mut self.windows {
            let free = &mut win.free;
            let far = (room.right() - 80.0).max(room.x);
            free.x = free.x.clamp((room.x + 80.0 - free.w).min(far), far);
            free.y = free.y.clamp(room.y, (room.bottom() - 40.0).max(room.y));
        }
    }

    pub fn set_gap(&mut self, gap: f64) {
        self.gap = gap;
    }

    pub fn room(&self) -> Rect {
        self.room
    }

    pub fn screen(&self) -> Rect {
        self.screen
    }

    fn area(&self) -> Rect {
        self.room.grown(-self.gap)
    }

    pub fn is_arranged(&self) -> bool {
        self.spaces[self.current].arranged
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
        let here = |w: &&Win| w.space == self.current && !w.minimized;
        self.windows.iter().filter(here)
    }

    pub fn minimized(&self) -> impl Iterator<Item = &Win> {
        let mut away: Vec<_> = self.windows.iter().filter(|w| w.minimized).collect();
        away.sort_by_key(|w| w.turn);
        away.into_iter()
    }

    // ---- Opening and closing -------------------------------------------------

    /// A new window: on the workspace the user is on, in the middle, on top.
    pub fn open(&mut self, id: Id, size: (f64, f64), parent: Option<Id>) {
        let area = self.area();
        let (w, h) = (size.0.min(area.w), size.1.min(area.h));
        let parent = parent.and_then(|p| self.get(p)).cloned();
        let around = parent.as_ref().map_or(area, |p| self.rect(p));
        let mut free = Rect::new(
            (around.x + (around.w - w) / 2.0).round(),
            (around.y + (around.h - h) / 2.0).round(),
            w,
            h,
        );
        let taken = |free: &Rect| {
            let mut all = self.shown();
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
            space: parent.as_ref().map_or(self.current, |p| p.space),
            before: self.current,
            least: SMALLEST,
            weight: 1.0,
            turn: self.opened,
            dialog: parent.is_some(),
        });
        self.focus = Some(id);
    }

    pub fn close(&mut self, id: Id) {
        self.windows.retain(|w| w.id != id);
        if self.focus == Some(id) {
            self.focus_top();
        }
    }

    pub fn set_least(&mut self, id: Id, least: (f64, f64)) {
        if let Some(win) = self.get_mut(id) {
            win.least = (least.0.max(SMALLEST.0), least.1.max(SMALLEST.1));
        }
    }

    /// The program took another size than it was offered.
    pub fn took(&mut self, id: Id, size: (f64, f64)) {
        let arranged = self.is_arranged();
        if let Some(win) = self.get_mut(id)
            && win.mode == Mode::Free
            && (!arranged || win.dialog)
        {
            (win.free.w, win.free.h) = size;
        }
    }

    // ---- Focus and workspaces ------------------------------------------------

    fn focus_top(&mut self) {
        let top = self.shown().next_back().map(|w| w.id);
        self.focus = top;
    }

    /// Take a window to the front, from wherever it is.
    pub fn raise(&mut self, id: Id) {
        let Some(at) = self.windows.iter().position(|w| w.id == id) else {
            return;
        };
        let mut win = self.windows.remove(at);
        win.minimized = false;
        self.current = win.space;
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

    pub fn go_to(&mut self, space: usize) {
        if space < SPACES {
            self.current = space;
            self.focus_top();
        }
    }

    /// Send a window to a workspace. The user stays.
    pub fn send(&mut self, id: Id, space: usize) {
        if space < SPACES
            && let Some(win) = self.get_mut(id)
        {
            (win.before, win.space) = (win.space, space);
            win.minimized = false;
            self.focus_top();
        }
    }

    /// The workspace the user is on.
    pub fn current(&self) -> usize {
        self.current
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
        let last = self.windows.iter().map(|w| w.space);
        let named = (0..SPACES).filter(|s| self.names[*s].is_some());
        let last = last.chain(named).chain([self.current]).max();
        (last.unwrap_or(0) + 2).min(SPACES)
    }

    pub fn windows(&self) -> &[Win] {
        &self.windows
    }

    /// Windows sent to a workspace were meant to be put out of sight.
    pub fn minimize_all_on(&mut self, space: usize) {
        for win in self.windows.iter_mut().filter(|w| w.space == space) {
            (win.space, win.minimized) = (win.before, true);
        }
        self.focus_top();
    }

    // ---- Places --------------------------------------------------------------

    pub fn minimize(&mut self, id: Id) {
        if let Some(win) = self.get_mut(id) {
            win.minimized = true;
            self.focus_top();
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

    pub fn toggle_arranged(&mut self) {
        let current = self.current;
        let space = &mut self.spaces[current];
        space.arranged = !space.arranged;
        if space.arranged {
            // Windows at a side stand in the row like all others
            let at_side = |w: &&mut Win| matches!(w.mode, Mode::Snapped(_));
            let mut here = self.windows.iter_mut();
            while let Some(win) = here.find(|w| w.space == current && at_side(w)) {
                win.mode = Mode::Free;
            }
        }
    }

    /// Whether the window stands in a column.
    fn is_column(&self, win: &Win) -> bool {
        win.mode == Mode::Free && !win.minimized && !win.dialog && self.spaces[win.space].arranged
    }

    /// Where a window dropped now would go.
    pub fn place_of(&self, drop: Drop) -> Rect {
        match drop {
            Drop::Fill => self.room,
            Drop::Zone(zone) => zone.rect(&self.area(), self.spaces[self.current].split, self.gap),
        }
    }

    /// The columns of a workspace from left to right.
    fn columns(&self, space: usize) -> Vec<&Win> {
        let here = |w: &&Win| w.space == space && self.is_column(w);
        let mut all: Vec<_> = self.windows.iter().filter(here).collect();
        all.sort_by_key(|w| w.turn);
        all
    }

    /// Where a window is now.
    pub fn rect(&self, win: &Win) -> Rect {
        let area = self.area();
        match win.mode {
            Mode::Fullscreen => self.screen,
            Mode::Filled => self.room,
            Mode::Snapped(zone) => zone.rect(&area, self.spaces[win.space].split, self.gap),
            Mode::Free if self.is_column(win) => self.column(win, &area),
            Mode::Free => win.free,
        }
    }

    fn column(&self, win: &Win, area: &Rect) -> Rect {
        let all = self.columns(win.space);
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
            // Nothing beyond the edges of a window that fills the screen
            let edges = if matches!(win.mode, Mode::Filled | Mode::Fullscreen) {
                Edges::default()
            } else {
                Edges::at(&rect, x, y)
            };
            (edges.any() || rect.contains(x, y)).then_some((win.id, edges))
        })
    }

    /// With the arrow keys: to a side, further out to a quarter or all of
    /// the desk, and back.
    pub fn push(&mut self, id: Id, dx: i32, dy: i32) {
        use Zone::{BottomLeft, BottomRight, Left, Right, TopLeft, TopRight};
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
