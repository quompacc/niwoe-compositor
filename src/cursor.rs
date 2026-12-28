//! The pointer. On another desktop that one draws it; in a copy of the
//! screen it is drawn here, from the theme chosen in the settings.

use niwoe_config::{FALLBACK_CURSOR_THEME, PACKAGED_CURSOR_THEME};
use niwoe_ui::cursor::{Shape, find, theme_roots};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::memory::{
    MemoryRenderBuffer, MemoryRenderBufferRenderElement,
};
use smithay::backend::renderer::element::surface::render_elements_from_surface_tree;
use smithay::input::pointer::{CursorIcon, CursorImageStatus, CursorImageSurfaceData};
use smithay::utils::{IsAlive, Logical, Physical, Point, Rectangle, Size, Transform};
use smithay::wayland::compositor::with_states;

use crate::monitors::View;
use crate::scene::Piece;
use crate::state::State;

/// So many shapes are kept, since the pointer changes back and forth.
const KEPT: usize = 8;

/// A shape read from its theme.
pub struct Drawn {
    icon: CursorIcon,
    /// Pixels.
    size: u32,
    buffer: MemoryRenderBuffer,
    pixels: (i32, i32),
    hotspot: (u32, u32),
}

impl Drawn {
    fn read(theme: &str, icon: CursorIcon, size: u32) -> Option<Self> {
        let roots = theme_roots();
        let mut names = vec![icon.name()];
        names.extend(icon.alt_names());
        // Any arrow is better than none
        names.push("left_ptr");
        let themes = [theme, PACKAGED_CURSOR_THEME, FALLBACK_CURSOR_THEME];
        let path = themes
            .iter()
            .find_map(|theme| find(&roots, theme, &names))?;
        let shape = Shape::load(&path, size)?;
        let pixels = (shape.image.width() as i32, shape.image.height() as i32);
        let (data, turn) = (shape.image.data(), Transform::Normal);
        let format = Fourcc::Argb8888;
        Some(Self {
            icon,
            size,
            buffer: MemoryRenderBuffer::from_slice(data, format, pixels, 1, turn, None),
            pixels,
            hotspot: shape.hotspot,
        })
    }
}

impl State {
    /// The pointer some programs draw themselves.
    pub fn program_pointer(
        &mut self,
        view: &View,
        corner: Point<i32, Physical>,
        out: &mut Vec<Piece>,
    ) {
        let CursorImageStatus::Surface(surface) = &self.cursor else {
            return;
        };
        let surface = surface.clone();
        if !surface.alive() {
            self.cursor = CursorImageStatus::default_named();
            return self.show_cursor();
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let hotspot = with_states(&surface, |states| {
            let data = states.data_map.get::<CursorImageSurfaceData>();
            data.and_then(|d| d.lock().ok().map(|d| d.hotspot))
        });
        let at = pointer.current_location() - hotspot.unwrap_or_default().to_f64();
        let at = view.px(at) - corner;
        out.extend(render_elements_from_surface_tree::<_, Piece>(
            self.screen.renderer(),
            &surface,
            at,
            view.scale,
            1.0,
            Kind::Cursor,
        ));
    }

    /// The pointer whoever draws it. `corner` is where the picture begins
    /// on the screen.
    pub fn whole_pointer(
        &mut self,
        view: &View,
        corner: Point<i32, Physical>,
        out: &mut Vec<Piece>,
    ) {
        self.program_pointer(view, corner, out);
        let (CursorImageStatus::Named(icon), Some(pointer)) =
            (&self.cursor, self.seat.get_pointer())
        else {
            return;
        };
        let (icon, scale, at) = (*icon, view.scale, pointer.current_location());
        if !view
            .screen
            .grown(f64::from(self.look.cursor.size))
            .contains(at.x, at.y)
        {
            return;
        }
        let size = (f64::from(self.look.cursor.size) * scale).round() as u32;
        let fits = |d: &Drawn| d.icon == icon && d.size == size;
        if !self.drawn_cursors.iter().any(fits) {
            let drawn = Drawn::read(&self.look.cursor.theme, icon, size);
            self.drawn_cursors.extend(drawn);
            if self.drawn_cursors.len() > KEPT {
                self.drawn_cursors.remove(0);
            }
        }
        let Some(drawn) = self.drawn_cursors.iter().find(|d| fits(d)) else {
            return;
        };
        let at = view.px(at) - corner;
        let at = Point::<i32, Physical>::from((
            at.x - drawn.hotspot.0 as i32,
            at.y - drawn.hotspot.1 as i32,
        ));
        // As many pixels as it has: the size was chosen for this scale
        let pixels = Size::<i32, Logical>::from(drawn.pixels);
        let size = pixels.to_f64().downscale(scale).to_i32_round();
        let element = MemoryRenderBufferRenderElement::from_buffer(
            self.screen.renderer(),
            at.to_f64(),
            &drawn.buffer,
            None,
            Some(Rectangle::from_size(pixels.to_f64())),
            Some(size),
            Kind::Cursor,
        );
        out.extend(element.ok().map(Piece::from));
    }
}
