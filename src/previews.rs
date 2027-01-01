//! Small live pictures of windows on a surface of the shell: it draws the
//! card, says where on it which window belongs, and never gets to see one.
//!
//! A window is halved until it is small, so that its text does not flicker,
//! and only when it has drawn something new.

use std::error::Error;

use serde::Deserialize;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::texture::TextureRenderElement;
use smithay::backend::renderer::element::{Id as ElementId, Kind};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::CommitCounter;
use smithay::backend::renderer::{Bind, Blit, ContextId, Offscreen, Texture, TextureFilter};
use smithay::desktop::layer_map_for_output;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Size, Transform};

use crate::capture::cover;
use crate::desk::Id;
use crate::layers::is_shown;
use crate::monitors::View;
use crate::scene::Piece;
use crate::state::State;
use crate::windows::Known;

/// More than any card has room for.
const MOST: usize = 64;
/// Windows that change their size would leave ever more behind.
const SPARE: usize = 16;

/// What only our shell asks for, beside the words of niri.
#[derive(Deserialize)]
#[expect(clippy::enum_variant_names)] // The name says whose words they are
pub enum Request {
    NiwoePreviews(Wanted),
    /// Which keys do what.
    NiwoeKeys,
    /// The computer is about to sleep, and it is back (`rest.rs`).
    NiwoeRest,
    NiwoeWake,
}

#[derive(Deserialize)]
pub struct Wanted {
    /// The namespace of the surface they lie on.
    surface: String,
    windows: Vec<Asked>,
}

#[derive(Deserialize)]
struct Asked {
    id: Id,
    /// Left, top, width and height, as parts of the surface.
    part: [f64; 4],
}

#[derive(Default)]
pub struct Previews {
    surface: String,
    shown: Vec<Preview>,
    /// Textures to draw into, kept for the next time.
    spare: Vec<GlesTexture>,
}

struct Preview {
    asked: Asked,
    /// The window has drawn since.
    old: bool,
    /// Not for copies of the screen, even when the window is gone.
    private: bool,
    picture: Option<Picture>,
    /// For this place there was none, until the window draws again.
    failed: Option<Size<i32, Physical>>,
}

struct Picture {
    /// Of the line round it.
    line: ElementId,
    /// Another one for every new picture.
    id: ElementId,
    texture: GlesTexture,
    /// The place it was made for.
    room: Size<i32, Physical>,
}

impl Previews {
    /// A window has drawn something. Whether that is to be seen here.
    pub fn touch(&mut self, id: Id) -> bool {
        let mut any = false;
        for preview in self.shown.iter_mut().filter(|p| p.asked.id == id) {
            (preview.old, any) = (true, true);
        }
        any
    }

    /// The surface is gone, and with it what lay on it.
    pub fn leave(&mut self, surface: &str) {
        if self.surface == surface {
            *self = Self::default();
        }
    }

    /// Over the surface `namespace` that lies at `card`.
    pub fn put(
        &self,
        namespace: &str,
        card: Rectangle<i32, Physical>,
        context: &ContextId<GlesTexture>,
        view: &View,
        line: [f32; 4],
        out: &mut Vec<Piece>,
    ) {
        if self.surface != namespace {
            return;
        }
        for preview in &self.shown {
            let Some(picture) = &preview.picture else {
                continue;
            };
            let room = placed(preview.asked.part, card);
            let size = texels(picture.texture.size());
            // Told in the units of the desk, shown to the pixel: what those
            // units cannot say at this scale is cut off, never stretched
            let told = size.to_f64().to_logical(view.scale);
            let told = Size::<i32, Logical>::from((told.w as i32, told.h as i32));
            let size: Size<i32, Physical> = told.to_f64().to_physical(view.scale).to_i32_round();
            let at =
                room.loc + Point::from(((room.size.w - size.w) / 2, (room.size.h - size.h) / 2));
            if preview.private && view.is_copy() {
                out.push(cover(Rectangle::new(at, size)));
                continue;
            }
            let all = Size::<i32, Logical>::from((size.w, size.h)).to_f64();
            let piece = TextureRenderElement::from_static_texture(
                picture.id.clone(),
                context.clone(),
                at.to_f64(),
                picture.texture.clone(),
                1,
                Transform::Normal,
                None,
                Some(Rectangle::from_size(all)),
                Some(told),
                None,
                Kind::Unspecified,
            );
            out.push(piece.into());
            // Or a window would melt into the card
            let all = Rectangle::new(at - Point::from((1, 1)), size + Size::from((2, 2)));
            let (look, kind) = (CommitCounter::default(), Kind::Unspecified);
            let id = picture.line.clone();
            out.push(SolidColorRenderElement::new(id, all, look, line, kind).into());
        }
    }
}

impl State {
    pub fn show_previews(&mut self, wanted: Wanted) -> Result<(), String> {
        let is_part = |v: &f64| (0.0..=1.0).contains(v);
        let sound = |asked: &Asked| asked.part.iter().all(is_part);
        if wanted.windows.len() > MOST || !wanted.windows.iter().all(sound) {
            return Err("not a place on the surface".into());
        }
        self.dirty = true;
        if wanted.windows.is_empty() {
            self.previews = Previews::default();
            return Ok(());
        }
        // Those shown already keep their picture
        let mut before = std::mem::take(&mut self.previews.shown);
        self.previews.surface = wanted.surface;
        let new = wanted.windows.into_iter().map(|asked| {
            let known = before.iter().position(|p| p.asked.id == asked.id);
            let known = known.map(|at| before.swap_remove(at));
            Preview {
                old: known.as_ref().is_none_or(|p| p.old),
                private: known.as_ref().is_some_and(|p| p.private),
                failed: None,
                picture: known.and_then(|p| p.picture),
                asked,
            }
        });
        self.previews.shown = new.collect();
        Ok(())
    }

    /// Before a screen is drawn: new pictures of what has changed.
    pub fn make_previews(&mut self, view: &View) {
        if self.previews.shown.is_empty() {
            return;
        }
        let Some(card) = self.preview_card(view) else {
            return;
        };
        for at in 0..self.previews.shown.len() {
            let preview = &mut self.previews.shown[at];
            let known = self.windows.get(&preview.asked.id);
            preview.private |= known.is_some_and(Known::is_private);
            let room = placed(preview.asked.part, card).size;
            let picture = preview.picture.as_ref();
            let tried = picture.map(|p| p.room).or(preview.failed);
            if !preview.old && tried == Some(room) {
                continue;
            }
            let id = preview.asked.id;
            let made = self.small_picture(view, id, room);
            if let Err(error) = &made {
                tracing::debug!("no preview of window {id}: {error}");
            }
            let preview = &mut self.previews.shown[at];
            preview.old = false;
            preview.failed = made.is_err().then_some(room);
            preview.picture = made.ok();
        }
    }

    /// The surface they lie on, if this screen shows it.
    fn preview_card(&self, view: &View) -> Option<Rectangle<i32, Physical>> {
        let map = layer_map_for_output(self.output(view.at));
        let mut all = map.layers();
        let card = all.find(|l| l.namespace() == self.previews.surface && is_shown(l))?;
        Some(
            map.layer_geometry(card)?
                .to_f64()
                .to_physical(view.scale)
                .to_i32_round(),
        )
    }

    fn small_picture(
        &mut self,
        view: &View,
        id: Id,
        room: Size<i32, Physical>,
    ) -> Result<Picture, Box<dyn Error>> {
        let known = self.windows.get(&id).filter(|k| k.placed);
        let window = known.ok_or("it is gone")?.window.geometry().size;
        let full = window.to_f64().to_physical(view.scale).to_i32_round();
        let small = fitted(full, room).ok_or("there is nothing to see")?;
        let pieces = self.window_copied(view, id, false);
        let ground = self.look.ground();
        let renderer = self.screen.renderer();
        let spare = &mut self.previews.spare;

        let mut now = taken(renderer, spare, full)?;
        {
            let mut target = renderer.bind(&mut now)?;
            let mut damage = OutputDamageTracker::new(full, view.scale, Transform::Normal);
            damage.render_output(renderer, &mut target, 0, &pieces, ground)?;
        }
        for size in halves(full, small) {
            let mut next = taken(renderer, spare, size)?;
            {
                let from = Rectangle::from_size(texels(now.size()));
                let source = renderer.bind(&mut now)?;
                let mut target = renderer.bind(&mut next)?;
                let to = Rectangle::from_size(size);
                // The graphics card keeps the order itself
                let _ = renderer.blit(&source, &mut target, from, to, TextureFilter::Linear)?;
            }
            spare.push(std::mem::replace(&mut now, next));
        }
        let too_many = spare.len().saturating_sub(SPARE);
        spare.drain(..too_many);
        Ok(Picture {
            line: ElementId::new(),
            id: ElementId::new(),
            texture: now,
            room,
        })
    }
}

fn texels(size: Size<i32, Buffer>) -> Size<i32, Physical> {
    (size.w, size.h).into()
}

/// One of the spare textures if it fits, else a new one.
fn taken(
    renderer: &mut GlesRenderer,
    spare: &mut Vec<GlesTexture>,
    size: Size<i32, Physical>,
) -> Result<GlesTexture, Box<dyn Error>> {
    if let Some(at) = spare.iter().position(|t| texels(t.size()) == size) {
        return Ok(spare.swap_remove(at));
    }
    let size = Size::<i32, Buffer>::from((size.w, size.h));
    Ok(renderer.create_buffer(Fourcc::Abgr8888, size)?)
}

/// That part of a surface, on whole pixels.
fn placed(part: [f64; 4], card: Rectangle<i32, Physical>) -> Rectangle<i32, Physical> {
    let [x, y, w, h] = part;
    let on = |v: f64, all: i32| (v * f64::from(all)).round() as i32;
    let from = Point::from((on(x, card.size.w), on(y, card.size.h)));
    let to = Point::from((on(x + w, card.size.w), on(y + h, card.size.h)));
    Rectangle::from_extremities(card.loc + from, card.loc + to)
}

/// As large as fits into `room` in its own shape, but never enlarged.
fn fitted(full: Size<i32, Physical>, room: Size<i32, Physical>) -> Option<Size<i32, Physical>> {
    if full.w <= 0 || full.h <= 0 || room.w <= 0 || room.h <= 0 {
        return None;
    }
    let by = f64::from(room.w) / f64::from(full.w);
    let by = by.min(f64::from(room.h) / f64::from(full.h)).min(1.0);
    let px = |v: i32| ((f64::from(v) * by).round() as i32).max(1);
    Some((px(full.w), px(full.h)).into())
}

/// The sizes on the way from `full` to `small`, each at least half the one
/// before: a larger step would leave pixels out.
fn halves(full: Size<i32, Physical>, small: Size<i32, Physical>) -> Vec<Size<i32, Physical>> {
    let mut all = Vec::new();
    let mut now = full;
    while now != small {
        let half = |now: i32, small: i32| (now.div_euclid(2) + now % 2).max(small);
        now = (half(now.w, small.w), half(now.h, small.h)).into();
        all.push(now);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_keeps_its_shape_and_is_never_enlarged() {
        let room = Size::from((336, 210));
        assert_eq!(fitted((3840, 2160).into(), room), Some((336, 189).into()));
        assert_eq!(fitted((600, 1200).into(), room), Some((105, 210).into()));
        assert_eq!(fitted((200, 100).into(), room), Some((200, 100).into()));
        assert_eq!(fitted((0, 100).into(), room), None);
    }

    #[test]
    fn no_step_leaves_pixels_out_and_the_last_one_fits() {
        for full in [(3840, 2160), (337, 191), (336, 189), (3840, 189), (5, 4000)] {
            let full = Size::from(full);
            let small = fitted(full, (336, 210).into()).unwrap();
            let mut now = full;
            for next in halves(full, small) {
                assert!(next.w * 2 >= now.w && next.h * 2 >= now.h, "{full:?}");
                now = next;
            }
            assert_eq!(now, small);
        }
    }

    #[test]
    fn a_request_of_the_shell_is_understood() {
        let line =
            r#"{"NiwoePreviews":{"surface":"card","windows":[{"id":3,"part":[0,0.5,1,0.5]}]}}"#;
        let Ok(Request::NiwoePreviews(wanted)) = serde_json::from_str(line) else {
            panic!("not read");
        };
        assert!(matches!(
            serde_json::from_str("\"NiwoeKeys\""),
            Ok(Request::NiwoeKeys)
        ));
        assert_eq!(wanted.surface, "card");
        let card = Rectangle::new((100, 50).into(), (200, 80).into());
        let place = placed(wanted.windows[0].part, card);
        assert_eq!(place, Rectangle::new((100, 90).into(), (200, 40).into()));
    }
}
