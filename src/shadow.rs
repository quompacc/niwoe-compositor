//! The shadow round a window. Only outside of it: glass would show it.

use std::hash::{DefaultHasher, Hash, Hasher};

use niwoe_tokens::Elevation;
use smithay::backend::renderer::element::{Element, Id, RenderElement};
use smithay::backend::renderer::gles::{
    GlesError, GlesFrame, GlesPixelProgram, GlesRenderer, Uniform, UniformName, UniformType,
};
use smithay::backend::renderer::utils::CommitCounter;
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Physical, Point, Rectangle, Scale, Size};

use crate::round::{self, Shape};

/// Draws the shadows. Without its program there are none, but all the rest.
pub struct Shadows(Option<GlesPixelProgram>);

/// How a window casts its shadow.
#[derive(Debug, Clone, Copy)]
pub struct Cast {
    pub level: Elevation,
    /// From 0 to 1, where it is darkest.
    pub strength: f32,
    /// See `Elevation::grain`.
    pub grain: f32,
}

/// One shadow in the picture.
#[derive(Debug)]
pub struct Shadow {
    id: Id,
    /// Changes with its shape and its strength.
    look: CommitCounter,
    /// The window, and all the shadow may reach.
    window: Shape,
    place: Rectangle<i32, Physical>,
    drop: i32,
    blur: f32,
    strength: f32,
    grain: f32,
    program: GlesPixelProgram,
}

impl Shadows {
    pub fn new(renderer: &mut GlesRenderer) -> Self {
        let names = [
            UniformName::new("middle", UniformType::_2f),
            UniformName::new("reach", UniformType::_2f),
            UniformName::new("blur", UniformType::_1f),
            UniformName::new("grain", UniformType::_1f),
            UniformName::new("area", UniformType::_4f),
            UniformName::new("corner", UniformType::_1f),
        ];
        let source = round::with_corners(include_str!("shaders/shadow.frag"));
        let program = renderer.compile_custom_pixel_shader(source, &names);
        if let Err(error) = &program {
            tracing::warn!("no shadows: {error}");
        }
        Self(program.ok())
    }

    /// Round a window at this place of a screen of this scale.
    pub fn round(&self, id: &Id, window: Shape, scale: f64, cast: Cast) -> Option<Shadow> {
        let program = self.0.clone()?;
        let (place, drop, blur) = reach(window.place, scale, cast.level);
        let mut look = DefaultHasher::new();
        (window.place.size.w, window.place.size.h, drop).hash(&mut look);
        (
            blur.to_bits(),
            window.corner.to_bits(),
            cast.strength.to_bits(),
            cast.grain.to_bits(),
        )
            .hash(&mut look);
        Some(Shadow {
            id: id.clone(),
            look: CommitCounter::from(look.finish() as usize),
            window,
            place,
            drop,
            blur,
            strength: cast.strength,
            grain: cast.grain,
            program,
        })
    }
}

/// All that a shadow may touch, how far it is moved down and how far it fades.
fn reach(
    window: Rectangle<i32, Physical>,
    scale: f64,
    level: Elevation,
) -> (Rectangle<i32, Physical>, i32, f32) {
    let drop = (f64::from(level.offset_y) * scale).round() as i32;
    let blur = level.blur * scale as f32;
    let far = blur.ceil() as i32;
    let place = Rectangle::new(
        window.loc + Point::from((-far, drop - far)),
        window.size + Size::from((2 * far, 2 * far)),
    );
    (place, drop, blur)
}

impl Element for Shadow {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.look
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        let size = Size::<i32, Buffer>::from((self.place.size.w, self.place.size.h));
        Rectangle::from_size(size.to_f64())
    }

    fn geometry(&self, _: Scale<f64>) -> Rectangle<i32, Physical> {
        self.place
    }
}

impl RenderElement<GlesRenderer> for Shadow {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        place: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _: &[Rectangle<i32, Physical>],
        _: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let shape = self.window.seen_from(place.loc);
        let window = shape.place;
        let outside = Rectangle::subtract_rects_many(damage.iter().copied(), shape.core());
        if outside.is_empty() {
            return Ok(());
        }
        let half = (window.size.w as f32 / 2.0, window.size.h as f32 / 2.0);
        let middle = (
            window.loc.x as f32 + half.0,
            (window.loc.y + self.drop) as f32 + half.1,
        );
        let values = [
            Uniform::new("middle", middle),
            Uniform::new("reach", half),
            Uniform::new("blur", self.blur),
            Uniform::new("grain", self.grain),
            Uniform::new("area", round::edges(window)),
            Uniform::new("corner", shape.corner),
        ];
        let size = Size::from((place.size.w, place.size.h));
        let (program, strength) = (&self.program, self.strength);
        frame.render_pixel_shader_to(program, src, place, size, Some(&outside), strength, &values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shadow_reaches_further_down_than_up_and_grows_with_the_scale() {
        let window = Rectangle::new((100, 100).into(), (400, 300).into());
        let (place, drop, blur) = reach(window, 1.0, Elevation::CARD);
        assert_eq!((drop, blur), (24, 60.0));
        assert_eq!(place, Rectangle::new((40, 64).into(), (520, 420).into()));
        let (place, drop, blur) = reach(window, 1.5, Elevation::CARD);
        assert_eq!((drop, blur), (36, 90.0));
        assert_eq!(place, Rectangle::new((10, 46).into(), (580, 480).into()));
    }
}
