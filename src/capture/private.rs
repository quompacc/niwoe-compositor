//! What no copy of the screen shows: the windows of the password manager.
//! There they are black, for a screenshot, a recording and a shared screen
//! alike. The user goes on seeing them.
//!
//! Asked anew for every copy, so that nothing can be out of date.

use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::{Id as ElementId, Kind};
use smithay::backend::renderer::utils::CommitCounter;
use smithay::utils::{Physical, Rectangle};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;

use crate::monitors::View;
use crate::scene::Piece;
use crate::windows::Known;

/// niri has the same in `system/niri/config.kdl` of niwoe-shell.
const PRIVATE: [&str; 1] = ["org.niwoe.Passwords"];

/// Marks the view of a copy.
const COPY: u64 = 1 << 63;

impl View {
    /// The same view, for a copy that others get to see.
    pub fn for_copy(mut self) -> Self {
        self.number |= COPY;
        self
    }

    pub fn is_copy(&self) -> bool {
        self.number & COPY != 0
    }
}

fn is_private(app: Option<&str>) -> bool {
    app.is_some_and(|app| PRIVATE.contains(&app))
}

impl Known {
    /// Others must not see what is in it.
    pub fn is_private(&self) -> bool {
        with_states(self.toplevel().wl_surface(), |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>();
            let data = data.and_then(|d| d.lock().ok());
            data.is_some_and(|d| is_private(d.app_id.as_deref()))
        })
    }
}

/// Takes the place of what is hidden.
pub fn cover(place: Rectangle<i32, Physical>) -> Piece {
    let (look, black) = (CommitCounter::default(), [0.0, 0.0, 0.0, 1.0]);
    // A copy is always drawn as a whole, so nobody has to know it again
    let id = ElementId::new();
    SolidColorRenderElement::new(id, place, look, black, Kind::Unspecified).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Rect;

    #[test]
    fn only_the_password_manager_is_private() {
        assert!(is_private(Some("org.niwoe.Passwords")));
        for app in [None, Some(""), Some("org.niwoe.Files"), Some("firefox")] {
            assert!(!is_private(app), "{app:?}");
        }
    }

    #[test]
    fn only_the_view_of_a_copy_is_one() {
        let view = View {
            at: 0,
            number: 3,
            scale: 1.0,
            origin: (0, 0).into(),
            screen: Rect::new(0.0, 0.0, 10.0, 10.0),
        };
        assert!(!view.is_copy());
        let copy = view.for_copy();
        assert!(copy.is_copy() && copy.number != 3);
    }
}
