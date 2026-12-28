//! Rectangles and their edges, in logical pixels.

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Larger by `by` on every side, smaller when it is negative.
    pub fn grown(&self, by: f64) -> Self {
        Self::new(
            self.x - by,
            self.y - by,
            self.w + 2.0 * by,
            self.h + 2.0 * by,
        )
    }
}

/// The edges of a window held by the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

/// How far outside a window its edge can be taken, and how far inside. The
/// inside stays narrow: scrollbars lie there.
const OUTSIDE: f64 = 8.0;
const INSIDE: f64 = 2.0;
/// The length of an edge that counts as the corner.
const CORNER: f64 = 20.0;

impl Edges {
    pub fn any(&self) -> bool {
        self.left || self.right || self.top || self.bottom
    }

    /// The edges of `rect` under a point, none away from them.
    pub fn at(rect: &Rect, x: f64, y: f64) -> Self {
        if !rect.grown(OUTSIDE).contains(x, y) || rect.grown(-INSIDE).contains(x, y) {
            return Self::default();
        }
        Self {
            left: x < rect.x + CORNER && (x < rect.x + INSIDE || !Self::between(y, rect.y, rect.h)),
            right: x >= rect.right() - CORNER
                && (x >= rect.right() - INSIDE || !Self::between(y, rect.y, rect.h)),
            top: y < rect.y + CORNER && (y < rect.y + INSIDE || !Self::between(x, rect.x, rect.w)),
            bottom: y >= rect.bottom() - CORNER
                && (y >= rect.bottom() - INSIDE || !Self::between(x, rect.x, rect.w)),
        }
    }

    fn between(at: f64, from: f64, length: f64) -> bool {
        at >= from + INSIDE && at < from + length - INSIDE
    }

    /// The edges nearest to a point inside, for resizing from anywhere.
    pub fn nearest(rect: &Rect, x: f64, y: f64) -> Self {
        let (fx, fy) = ((x - rect.x) / rect.w, (y - rect.y) / rect.h);
        let middle = |f: f64| (0.33..0.67).contains(&f);
        // In the middle of a side only that side moves
        let (across, along) = if middle(fx) && middle(fy) {
            (true, true)
        } else {
            (!middle(fx), !middle(fy))
        };
        Self {
            left: across && fx < 0.5,
            right: across && fx >= 0.5,
            top: along && fy < 0.5,
            bottom: along && fy >= 0.5,
        }
    }
}
