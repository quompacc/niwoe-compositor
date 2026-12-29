//! The screens of the desk. A workspace goes over all of them, so they are
//! switched together. A window belongs to one screen, though it may reach
//! over to the next.

use super::{Desk, Id, Mode, Rect, SPACES, Space, Win, Zone};

#[derive(Debug, Clone)]
pub struct Place {
    pub name: String,
    /// Never used for another screen, also while this one is unplugged.
    pub number: u64,
    pub screen: Rect,
    /// The screen without what the bars of the shell take.
    pub room: Rect,
    pub(super) spaces: [Space; SPACES],
}

impl Place {
    pub(super) fn new(name: &str, number: u64, screen: Rect, room: Rect, arranged: bool) -> Self {
        let space = Space {
            split: (0.5, 0.5),
            arranged,
        };
        Self {
            name: name.into(),
            number,
            screen,
            room,
            spaces: [space; SPACES],
        }
    }
}

impl Win {
    /// Lie on `to` as it lay on `from`, all of it if that is possible: what
    /// was visible on a large screen has to be on a small one too.
    fn shift(&mut self, from: &Rect, to: &Place) {
        let same = (from.w, from.h) == (to.screen.w, to.screen.h);
        self.shift_in_reach(from, to);
        let (free, room) = (&mut self.free, &to.room);
        if !same {
            free.x = free.x.min(room.right() - free.w).max(room.x);
            free.y = free.y.min(room.bottom() - free.h).max(room.y);
        }
    }

    /// The same, but it may hang over the edge as before.
    fn shift_in_reach(&mut self, from: &Rect, to: &Place) {
        let (free, room) = (&mut self.free, &to.room);
        free.x += to.screen.x - from.x;
        free.y += to.screen.y - from.y;
        let far = (room.right() - 80.0).max(room.x);
        free.x = free.x.clamp((room.x + 80.0 - free.w).min(far), far);
        free.y = free.y.clamp(room.y, (room.bottom() - 40.0).max(room.y));
    }
}

/// A screen as it is now: its name, all of it, and what the bars leave.
pub type Shape = (String, Rect, Rect);

impl Desk {
    /// All the screens there are, in the order they are counted. At least
    /// one. The windows of one that is gone move to the first, and go back
    /// when it is there again.
    pub fn set_screens(&mut self, shapes: &[Shape]) {
        if shapes.is_empty() {
            return;
        }
        let active = self.places[self.here].number;
        let before = std::mem::take(&mut self.places);
        let mut known: Vec<_> = before.iter().cloned().chain(self.away.drain(..)).collect();
        for (name, screen, room) in shapes {
            let place = match known.iter().position(|p| p.name == *name) {
                Some(at) => {
                    let old = known.remove(at);
                    Place {
                        screen: *screen,
                        room: *room,
                        ..old
                    }
                }
                None => {
                    self.numbers += 1;
                    Place::new(name, self.numbers, *screen, *room, self.arranged)
                }
            };
            self.places.push(place);
        }
        self.away = known;
        let index = |number| self.places.iter().position(|p| p.number == number);
        for win in &mut self.windows {
            let old = &before[win.place];
            let back = win.home.and_then(|(number, r)| Some((index(number)?, r)));
            if let Some((place, (from, free))) = back {
                (win.place, win.home, win.free) = (place, None, free);
                win.shift(&from, &self.places[place]);
                continue;
            } else if let Some(place) = index(old.number) {
                win.place = place;
            } else {
                win.home.get_or_insert((old.number, (old.screen, win.free)));
                win.place = 0;
            }
            win.shift(&old.screen, &self.places[win.place]);
        }
        self.here = index(active).unwrap_or(0);
        if self.focused_shown().is_none() {
            self.focus_top(self.here);
        }
    }

    pub fn places(&self) -> &[Place] {
        &self.places
    }

    /// The screen the user is on: new windows open there.
    pub fn here(&self) -> usize {
        self.here
    }

    pub fn be_on(&mut self, place: usize) {
        if place < self.places.len() {
            self.here = place;
        }
    }

    /// The screen at a point, or the nearest one.
    pub fn place_at(&self, x: f64, y: f64) -> usize {
        let away = |place: &Place| {
            let s = &place.screen;
            if s.contains(x, y) {
                return -1.0;
            }
            let dx = (s.x - x).max(x - s.right()).max(0.0);
            let dy = (s.y - y).max(y - s.bottom()).max(0.0);
            dx.hypot(dy)
        };
        let all = self.places.iter().enumerate();
        let nearest = all.min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)));
        nearest.map_or(0, |(at, _)| at)
    }

    /// The next screen to the left (`dx` -1) or right of one.
    fn beside(&self, place: usize, dx: i32) -> Option<usize> {
        let from = &self.places[place].screen;
        let way = |s: &Rect| {
            if dx < 0 {
                from.x - s.right()
            } else {
                s.x - from.right()
            }
        };
        let level = |s: &Rect| s.y < from.bottom() && s.bottom() > from.y;
        let all = self.places.iter().enumerate();
        // Rounded sizes may let two neighbours overlap by a pixel
        all.filter(|(at, p)| *at != place && way(&p.screen) > -2.0 && level(&p.screen))
            .min_by(|(_, a), (_, b)| way(&a.screen).total_cmp(&way(&b.screen)))
            .map(|(at, _)| at)
    }

    /// Take a window to another screen.
    pub fn move_over(&mut self, id: Id, place: usize) {
        let Some(from) = self.get(id).map(|w| w.place) else {
            return;
        };
        if from == place || place >= self.places.len() {
            return;
        }
        let (old, new) = (self.places[from].screen, self.places[place].clone());
        if let Some(win) = self.get_mut(id) {
            (win.place, win.home) = (place, None);
            win.shift(&old, &new);
        }
        self.here = place;
    }

    /// A window at the outer side goes on to the next screen.
    pub(super) fn push_over(&mut self, id: Id, dx: i32) -> bool {
        use Zone::{BottomLeft, BottomRight, Left, Right, TopLeft, TopRight};
        let Some((place, mode)) = self.get(id).map(|w| (w.place, w.mode)) else {
            return false;
        };
        let to = match (mode, dx) {
            (Mode::Snapped(Left), -1) => Right,
            (Mode::Snapped(TopLeft), -1) => TopRight,
            (Mode::Snapped(BottomLeft), -1) => BottomRight,
            (Mode::Snapped(Right), 1) => Left,
            (Mode::Snapped(TopRight), 1) => TopLeft,
            (Mode::Snapped(BottomRight), 1) => BottomLeft,
            _ => return false,
        };
        let Some(next) = self.beside(place, dx) else {
            return false;
        };
        self.move_over(id, next);
        self.set_mode(id, Mode::Snapped(to));
        true
    }
}
