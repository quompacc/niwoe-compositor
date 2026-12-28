//! Where the screens lie beside each other.

use super::Rect;

/// Where the user wants a screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Wish {
    /// To the right of all others.
    Auto,
    At(f64, f64),
    RightOf(String),
    LeftOf(String),
    Below(String),
    Above(String),
}

/// Give every screen (name, size, wish) a place, so that none lies on
/// another. A wish that cannot be fulfilled counts as `Auto`.
pub fn lay_out(screens: &[(String, (f64, f64), Wish)]) -> Vec<(f64, f64)> {
    let mut placed: Vec<Option<Rect>> = vec![None; screens.len()];
    // Fixed places first, then those that depend on another, then the rest
    for round in 0..=screens.len() + 1 {
        for (at, (_, (w, h), wish)) in screens.iter().enumerate() {
            if placed[at].is_some() {
                continue;
            }
            let other = |name: &String| {
                let index = screens.iter().position(|(n, ..)| n == name)?;
                placed[index]
            };
            let (w, h) = (*w, *h);
            let corner = match wish {
                Wish::At(x, y) if round == 0 => Some((*x, *y)),
                Wish::RightOf(name) => other(name).map(|o| (o.right(), o.y)),
                Wish::LeftOf(name) => other(name).map(|o| (o.x - w, o.y)),
                Wish::Below(name) => other(name).map(|o| (o.x, o.bottom())),
                Wish::Above(name) => other(name).map(|o| (o.x, o.y - h)),
                _ => None,
            };
            let rect = corner.map(|(x, y)| Rect::new(x, y, w, h));
            let free = rect.filter(|r| !placed.iter().flatten().any(|o| overlap(r, o)));
            // Nothing else can come any more
            let rest = round > screens.len();
            placed[at] = free.or_else(|| {
                rest.then(|| {
                    let ends = placed.iter().flatten().map(Rect::right);
                    let right = ends.reduce(f64::max).unwrap_or(0.0);
                    Rect::new(right, 0.0, w, h)
                })
            });
        }
    }
    let corners = placed.into_iter().flatten().map(|r| (r.x, r.y));
    corners.collect()
}

fn overlap(a: &Rect, b: &Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lay(wishes: &[(&str, Wish)]) -> Vec<(f64, f64)> {
        let size = (100.0, 50.0);
        let all = wishes.iter().map(|(n, w)| ((*n).into(), size, w.clone()));
        lay_out(&all.collect::<Vec<_>>())
    }

    #[test]
    fn screens_without_a_wish_stand_in_a_row() {
        let all = lay(&[("a", Wish::Auto), ("b", Wish::Auto)]);
        assert_eq!(all, [(0.0, 0.0), (100.0, 0.0)]);
        let all = lay(&[("a", Wish::Auto), ("b", Wish::At(0.0, 20.0))]);
        assert_eq!(all, [(100.0, 0.0), (0.0, 20.0)]);
    }

    #[test]
    fn a_screen_can_stand_beside_another() {
        let all = lay(&[
            ("a", Wish::LeftOf("b".into())),
            ("b", Wish::At(500.0, 0.0)),
            ("c", Wish::Below("a".into())),
        ]);
        assert_eq!(all, [(400.0, 0.0), (500.0, 0.0), (400.0, 50.0)]);
    }

    #[test]
    fn none_lies_on_another_and_none_is_lost() {
        let all = lay(&[
            ("a", Wish::At(0.0, 0.0)),
            ("b", Wish::At(50.0, 0.0)),
            ("c", Wish::RightOf("gone".into())),
            ("d", Wish::Above("d".into())),
        ]);
        assert_eq!(all, [(0.0, 0.0), (100.0, 0.0), (200.0, 0.0), (300.0, 0.0)]);
    }
}
