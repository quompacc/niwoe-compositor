//! Pictures the compositor draws itself, with the drawing functions of all
//! NIWOE programs and at the exact pixels of the screen.

use niwoe_scene::draw;
use niwoe_scene::kit::{self, Rect};
use niwoe_tokens::{Color, Palette, WindowBar};
use niwoe_ui::scale::{self, Scale};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::{
    MemoryRenderBuffer, MemoryRenderBufferRenderElement,
};
use smithay::backend::renderer::element::{Element, Id, Kind};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size, Transform};
use tiny_skia::{PathBuilder, Pixmap, PixmapMut};

use crate::glass::{Glass, Shared, Under};
use crate::scene::Piece;

/// The buttons are those of every NIWOE program, to the pixel.
pub const BAR: WindowBar = WindowBar::DEFAULT;

pub struct Picture {
    /// Of the glass behind it.
    id: Id,
    blur: Shared,
    buffer: MemoryRenderBuffer,
    pixels: (i32, i32),
    /// Logical.
    size: (i32, i32),
}

impl Picture {
    pub fn new(size: (f64, f64), at_scale: f64, draw: impl FnOnce(&mut PixmapMut)) -> Self {
        let _entered = scale::enter(Scale::from_steps((at_scale * 120.0).round() as u32));
        let (w, h) = (size.0.ceil().max(1.0) as u32, size.1.ceil().max(1.0) as u32);
        // Only a picture without any size cannot be made
        let mut pixmap = Pixmap::new(scale::len(w), scale::len(h)).expect("a size");
        draw(&mut pixmap.as_mut());
        let pixels = (pixmap.width() as i32, pixmap.height() as i32);
        let (format, turn) = (Fourcc::Abgr8888, Transform::Normal);
        Self {
            id: Id::new(),
            blur: Shared::default(),
            buffer: MemoryRenderBuffer::from_slice(pixmap.data(), format, pixels, 1, turn, None),
            pixels,
            size: (w as i32, h as i32),
        }
    }

    /// The picture, and the glass behind it: of `under`, the window it lies
    /// on, if that is glass too, else its own.
    pub fn put(
        &self,
        renderer: &mut GlesRenderer,
        (x, y): (f64, f64),
        scale: f64,
        glass: &Glass,
        under: Option<&Under>,
        out: &mut Vec<Piece>,
    ) {
        let at = Point::<f64, Physical>::from(((x * scale).round(), (y * scale).round()));
        let (size, kind) = (Some(self.size.into()), Kind::Unspecified);
        // The whole picture; without this a part as large as `size` is shown
        let pixels = Size::<i32, Logical>::from(self.pixels);
        let all = Some(Rectangle::from_size(pixels.to_f64()));
        let buffer = &self.buffer;
        let image = MemoryRenderBufferRenderElement::from_buffer(
            renderer, at, buffer, None, all, size, kind,
        );
        if let Ok(image) = image {
            let place = image.geometry(scale.into());
            out.push(image.into());
            let id = || self.id.clone();
            let pane = under
                .and_then(|under| glass.again(under, scale, id(), place))
                .or_else(|| glass.pane(id(), vec![place], self.blur.clone()));
            out.extend(pane.map(Piece::from));
        }
    }
}

/// The ground of a bar: the tint of the file manager's glass.
pub fn ground(out: &mut PixmapMut, p: Palette, w: f64, h: f64) {
    let all = Rect::new(0.0, 0.0, w as f32, h as f32);
    kit::round_fill(out, all, 0.0, WindowBar::ground(p, true));
}

/// A drawing on a field of 24, strokes as thick as those of the symbols.
pub fn strokes(out: &mut PixmapMut, r: &Rect, ink: Color, lines: &[&[(f32, f32)]]) {
    let part = BAR.icon as f32 / 24.0;
    let (x, y) = (
        r.x + (r.w - BAR.icon as f32) / 2.0,
        r.middle() - BAR.icon as f32 / 2.0,
    );
    let mut path = PathBuilder::new();
    for line in lines {
        for (n, (px, py)) in line.iter().enumerate() {
            let (px, py) = (x + px * part, y + py * part);
            if n == 0 {
                path.move_to(px, py);
            } else {
                path.line_to(px, py);
            }
        }
    }
    if let Some(path) = path.finish() {
        draw::stroke(out, &path, ink, 1.5 * part);
    }
}
