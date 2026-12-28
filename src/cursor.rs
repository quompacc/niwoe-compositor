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

use crate::scene::Piece;
use crate::state::State;

/// The shape read last.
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
    pub fn program_pointer(&mut self, corner: Point<i32, Physical>, out: &mut Vec<Piece>) {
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
        let scale = self.output.current_scale().fractional_scale();
        let at = pointer.current_location() - hotspot.unwrap_or_default().to_f64();
        let at = at.to_physical(scale).to_i32_round::<i32>() - corner;
        out.extend(render_elements_from_surface_tree::<_, Piece>(
            self.screen.renderer(),
            &surface,
            at,
            scale,
            1.0,
            Kind::Cursor,
        ));
    }

    /// The pointer whoever draws it. `corner` is where the picture begins
    /// on the screen.
    pub fn whole_pointer(&mut self, corner: Point<i32, Physical>, out: &mut Vec<Piece>) {
        self.program_pointer(corner, out);
        let (CursorImageStatus::Named(icon), Some(pointer)) =
            (&self.cursor, self.seat.get_pointer())
        else {
            return;
        };
        let (icon, scale) = (*icon, self.output.current_scale().fractional_scale());
        let size = (f64::from(self.look.cursor.size) * scale).round() as u32;
        let known = self.drawn_cursor.take();
        self.drawn_cursor = known
            .filter(|d| d.icon == icon && d.size == size)
            .or_else(|| Drawn::read(&self.look.cursor.theme, icon, size));
        let Some(drawn) = &self.drawn_cursor else {
            return;
        };
        let at = pointer.current_location().to_physical(scale);
        let at = at.to_i32_round::<i32>() - corner;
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
