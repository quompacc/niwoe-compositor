//! Round corners of windows ("Schwebend"): what a program draws, the glass
//! behind it, the line and the shadow round it all follow the same shape.

use std::hash::{DefaultHasher, Hash, Hasher};

use smithay::backend::renderer::Frame;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement};
use smithay::backend::renderer::gles::{
    GlesError, GlesFrame, GlesPixelProgram, GlesRenderer, GlesTexProgram, Uniform, UniformName,
    UniformType,
};
use smithay::backend::renderer::utils::{CommitCounter, DamageSet, OpaqueRegions};
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform};

type Place = Rectangle<i32, Physical>;

/// An area and a radius that cut nothing away.
pub const EVERYWHERE: ([f32; 4], f32) = ([-1e5, -1e5, 1e5, 1e5], 0.0);

/// A window on the screen and the radius of its corners, in pixels.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    pub place: Place,
    pub corner: f32,
}

impl Shape {
    /// The same one, counted from `origin`.
    pub fn seen_from(self, origin: Point<i32, Physical>) -> Self {
        let place = Rectangle::new(self.place.loc - origin, self.place.size);
        Self { place, ..self }
    }

    /// What its corners leave whole: a cross of two rectangles.
    pub fn core(&self) -> [Place; 2] {
        let far = self.corner.ceil() as i32;
        let inset = |x: i32, y: i32| {
            let (r, size) = (self.place, self.place.size);
            let size = ((size.w - 2 * x).max(0), (size.h - 2 * y).max(0));
            Rectangle::new(r.loc + Point::from((x, y)), size.into())
        };
        [inset(far, 0), inset(0, far)]
    }

    /// What of these parts no corner touches.
    pub fn uncut(&self, parts: &[Place]) -> Vec<Place> {
        let core = self.core();
        let mut left = Vec::new();
        for part in parts {
            left.extend(part.intersection(core[0]));
            // The second one only beside the first: no pixel twice
            let sides = part.intersection(core[1]);
            left.extend(Rectangle::subtract_rects_many(sides, [core[0]]));
        }
        left
    }

    /// As its pixels lie in memory, which may be turned.
    pub fn in_memory(&self, frame: &GlesFrame<'_, '_>) -> ([f32; 4], f32) {
        let turn = frame.transformation();
        let place = turn.transform_rect_in(self.place, &frame.output_size());
        (edges(place), self.corner)
    }
}

/// Left, top, right and bottom.
pub fn edges(r: Place) -> [f32; 4] {
    let (x, y) = (r.loc.x, r.loc.y);
    [x, y, x + r.size.w, y + r.size.h].map(|v| v as f32)
}

/// A shader that asks what lies `inside` a round shape.
pub fn with_corners(shader: &str) -> String {
    shader.replace("//_ROUND_", include_str!("shaders/round.glsl"))
}

/// The program that cuts what a window shows.
pub fn cutter(renderer: &mut GlesRenderer) -> Result<GlesTexProgram, GlesError> {
    let names = [
        UniformName::new("area", UniformType::_4f),
        UniformName::new("corner", UniformType::_1f),
    ];
    let source = with_corners(include_str!("shaders/cut.frag"));
    renderer.compile_custom_texture_shader(source, &names)
}

/// A surface of a window, cut to its shape.
#[derive(Debug)]
pub struct Cut {
    surface: WaylandSurfaceRenderElement<GlesRenderer>,
    shape: Shape,
    program: GlesTexProgram,
}

impl Cut {
    pub fn new(
        surface: WaylandSurfaceRenderElement<GlesRenderer>,
        shape: Shape,
        program: GlesTexProgram,
    ) -> Self {
        Self {
            surface,
            shape,
            program,
        }
    }
}

impl Element for Cut {
    fn id(&self) -> &Id {
        self.surface.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.surface.current_commit()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.surface.src()
    }

    fn geometry(&self, scale: Scale<f64>) -> Place {
        self.surface.geometry(scale)
    }

    fn transform(&self) -> Transform {
        self.surface.transform()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.surface.damage_since(scale, commit)
    }

    /// Without the corners, or nobody would draw what lies behind them.
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let shape = self.shape.seen_from(self.geometry(scale).loc);
        let whole = self.surface.opaque_regions(scale);
        shape.uncut(&whole).into_iter().collect()
    }

    fn alpha(&self) -> f32 {
        self.surface.alpha()
    }

    fn kind(&self) -> Kind {
        self.surface.kind()
    }
}

// No `underlying_storage`: shown past the renderer it would not be cut.
impl RenderElement<GlesRenderer> for Cut {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        place: Place,
        damage: &[Place],
        opaque: &[Place],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        // Some programs draw a shadow of their own round the window
        let window = self.shape.seen_from(place.loc).place;
        let within = damage.iter().filter_map(|r| r.intersection(window));
        let within: Vec<Place> = within.filter(|r| !r.is_empty()).collect();
        if within.is_empty() {
            return Ok(());
        }
        let (area, corner) = self.shape.in_memory(frame);
        let values = vec![Uniform::new("area", area), Uniform::new("corner", corner)];
        frame.override_default_tex_program(self.program.clone(), values);
        let drawn = self.surface.draw(frame, src, place, &within, opaque, cache);
        frame.clear_tex_program_override();
        drawn
    }
}

/// Draws the lines round windows. Without its program they stay square.
pub struct Rings(Option<GlesPixelProgram>);

/// One such line.
#[derive(Debug)]
pub struct Ring {
    id: Id,
    /// Changes with its shape and its colour.
    look: CommitCounter,
    /// Its outer edge, and how wide it is.
    outer: Shape,
    wide: f32,
    color: [f32; 4],
    program: GlesPixelProgram,
}

impl Rings {
    pub fn new(renderer: &mut GlesRenderer) -> Self {
        let names = [
            UniformName::new("color", UniformType::_4f),
            UniformName::new("wide", UniformType::_1f),
            UniformName::new("corner", UniformType::_1f),
        ];
        let source = with_corners(include_str!("shaders/ring.frag"));
        let program = renderer.compile_custom_pixel_shader(source, &names);
        if let Err(error) = &program {
            tracing::warn!("no round lines: {error}");
        }
        Self(program.ok())
    }

    /// Between a window and `outer`.
    pub fn round(&self, id: &Id, window: Shape, outer: Place, color: [f32; 4]) -> Option<Ring> {
        let program = self.0.clone()?;
        let wide = (window.place.loc.x - outer.loc.x).max(1) as f32;
        let corner = window.corner + wide;
        let mut look = DefaultHasher::new();
        (outer.size.w, outer.size.h).hash(&mut look);
        color.map(f32::to_bits).hash(&mut look);
        (wide.to_bits(), corner.to_bits()).hash(&mut look);
        Some(Ring {
            id: id.clone(),
            look: CommitCounter::from(look.finish() as usize),
            outer: Shape {
                place: outer,
                corner,
            },
            wide,
            color,
            program,
        })
    }
}

impl Element for Ring {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.look
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        let size = self.outer.place.size;
        Rectangle::from_size(Size::<i32, Buffer>::from((size.w, size.h)).to_f64())
    }

    fn geometry(&self, _: Scale<f64>) -> Place {
        self.outer.place
    }
}

impl RenderElement<GlesRenderer> for Ring {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        place: Place,
        damage: &[Place],
        _: &[Place],
        _: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        // Not over the whole window, only its edge and its corners
        let wide = self.wide as i32;
        let [tall, broad] = self.outer.seen_from(place.loc).core();
        let less = |r: Place, x: i32, y: i32| {
            let size = ((r.size.w - 2 * x).max(0), (r.size.h - 2 * y).max(0));
            Rectangle::new(r.loc + Point::from((x, y)), size.into())
        };
        let core = [less(tall, 0, wide), less(broad, wide, 0)];
        let edge = Rectangle::subtract_rects_many(damage.iter().copied(), core);
        if edge.is_empty() {
            return Ok(());
        }
        let values = [
            Uniform::new("color", self.color),
            Uniform::new("wide", self.wide),
            Uniform::new("corner", self.outer.corner),
        ];
        let size = Size::from((place.size.w, place.size.h));
        frame.render_pixel_shader_to(&self.program, src, place, size, Some(&edge), 1.0, &values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_core_leaves_out_the_corners_and_nothing_else() {
        let shape = Shape {
            place: Rectangle::new((10, 20).into(), (100, 60).into()),
            corner: 11.5,
        };
        let [tall, broad] = shape.core();
        assert_eq!(tall, Rectangle::new((22, 20).into(), (76, 60).into()));
        assert_eq!(broad, Rectangle::new((10, 32).into(), (100, 36).into()));
        let corners = Rectangle::subtract_rects_many([shape.place], [tall, broad]);
        let left: i32 = corners.iter().map(|r| r.size.w * r.size.h).sum();
        assert_eq!(left, 4 * 12 * 12);
        let uncut: i32 = shape
            .uncut(&[shape.place])
            .iter()
            .map(|r| r.size.w * r.size.h)
            .sum();
        assert_eq!(uncut + left, 100 * 60);
    }

    #[test]
    fn a_window_smaller_than_its_corners_has_no_core() {
        let shape = Shape {
            place: Rectangle::from_size((16, 100).into()),
            corner: 12.0,
        };
        assert_eq!(shape.core()[0].size.w, 0);
        assert_eq!(edges(shape.place), [0.0, 0.0, 16.0, 100.0]);
    }
}
