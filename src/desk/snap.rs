//! Places a window can take on the desk besides a free one.

use super::geometry::Rect;

/// Half or quarter of the desk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// How near the pointer comes to the border of the desk to snap.
const NEAR: f64 = 12.0;
/// The part of the height at each end that means a quarter.
const QUARTER: f64 = 0.2;

impl Zone {
    pub fn is_left(self) -> bool {
        matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft)
    }

    pub fn is_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }

    pub fn is_half(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// The place in `area`, divided at `split`, with `gap` between.
    pub fn rect(self, area: &Rect, split: (f64, f64), gap: f64) -> Rect {
        let (x, w) = part(area.x, area.w, split.0, gap, self.is_left());
        let (y, h) = if self.is_half() {
            (area.y, area.h)
        } else {
            part(area.y, area.h, split.1, gap, self.is_top())
        };
        Rect::new(x, y, w, h)
    }
}

fn part(from: f64, length: f64, split: f64, gap: f64, first: bool) -> (f64, f64) {
    let middle = (length * split).round();
    if first {
        (from, middle - gap / 2.0)
    } else {
        (from + middle + gap / 2.0, length - middle - gap / 2.0)
    }
}

/// Where a window goes when it is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    Zone(Zone),
    Fill,
}

pub fn drop_at(screen: &Rect, x: f64, y: f64) -> Option<Drop> {
    let part = (y - screen.y) / screen.h;
    let side = |half, top, bottom| {
        Some(Drop::Zone(if part < QUARTER {
            top
        } else if part > 1.0 - QUARTER {
            bottom
        } else {
            half
        }))
    };
    if x < screen.x + NEAR {
        side(Zone::Left, Zone::TopLeft, Zone::BottomLeft)
    } else if x >= screen.right() - NEAR {
        side(Zone::Right, Zone::TopRight, Zone::BottomRight)
    } else if y < screen.y + NEAR {
        Some(Drop::Fill)
    } else {
        None
    }
}
