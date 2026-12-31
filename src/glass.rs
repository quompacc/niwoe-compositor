//! Glass: what lies behind a bar, a menu or a window shows through it
//! blurred. Programs say which part of them is glass
//! (`ext-background-effect-v1`); the rest of the look is their own colour
//! over it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::{Rc, Weak};

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement};
use smithay::backend::renderer::gles::{
    GlesError, GlesFrame, GlesRenderer, GlesTexProgram, GlesTexture, Uniform, UniformName,
    UniformType,
};
use smithay::backend::renderer::utils::CommitCounter;
use smithay::backend::renderer::{
    Bind, BlitFrame, Frame, FrameContext, Offscreen, Renderer, Texture, TextureFilter,
};
use smithay::desktop::PopupManager;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform};
use smithay::wayland::background_effect::{
    BackgroundEffectSurfaceCachedState, ExtBackgroundEffectHandler,
};
use smithay::wayland::compositor::{RectangleKind, RegionAttributes, with_states};

use crate::monitors::View;
use crate::round::{self, Cut, Shape, edges};
use crate::scene::Piece;
use crate::state::State;

/// As every glass of NIWOE looks.
const BLUR: niwoe_tokens::Blur = niwoe_tokens::Blur::DEFAULT;
const STEPS: usize = BLUR.steps;
/// Pixels round the glass whose colour still reaches into it. Without them
/// its edges would look smeared.
const MARGIN: i32 = 64;

/// Terminals that are translucent but do not say so.
const SILENT: [&str; 1] = ["kitty"];

pub fn is_silent_glass(app: &str) -> bool {
    SILENT.contains(&app)
}

impl ExtBackgroundEffectHandler for State {}

#[derive(Debug, Clone)]
struct Programs {
    blur: GlesTexProgram,
    glass: GlesTexProgram,
    cut: GlesTexProgram,
}

/// Makes the glass. Without its programs there is none, but all the rest.
pub struct Glass {
    programs: Option<Programs>,
    /// The blur made for copies of the screen, to be dropped with them.
    copies: RefCell<Vec<Weak<RefCell<Kept>>>>,
}

impl Glass {
    pub fn new(renderer: &mut GlesRenderer) -> Self {
        let programs = Programs::compile(renderer);
        if let Err(error) = &programs {
            tracing::warn!("no blur behind glass: {error}");
        }
        Self {
            programs: programs.ok(),
            copies: RefCell::default(),
        }
    }

    /// Nobody copies the screen any more.
    pub fn forget_copies(&self) {
        for kept in self.copies.borrow_mut().drain(..) {
            if let Some(kept) = kept.upgrade() {
                kept.borrow_mut().textures.clear();
            }
        }
    }

    /// The menus of a surface, from the front to the back. `origin` is where
    /// the window begins in the surface.
    pub fn menus(
        &self,
        renderer: &mut GlesRenderer,
        root: &WlSurface,
        origin: Point<i32, Logical>,
        at: Point<i32, Physical>,
        view: &View,
        out: &mut Vec<Piece>,
    ) {
        for (popup, offset) in PopupManager::popups_for_surface(root) {
            let offset = (origin + offset - popup.geometry().loc).to_f64();
            let offset = offset.to_physical(view.scale).to_i32_round();
            self.surface(
                renderer,
                popup.wl_surface(),
                at + offset,
                view,
                None,
                None,
                out,
            );
        }
    }

    /// A surface without its menus. `whole` is a part that is glass even if
    /// the program does not say so. With a `shape` all of it is cut to that.
    #[allow(clippy::too_many_arguments)]
    pub fn surface(
        &self,
        renderer: &mut GlesRenderer,
        surface: &WlSurface,
        at: Point<i32, Physical>,
        view: &View,
        whole: Option<Rectangle<i32, Logical>>,
        shape: Option<Shape>,
        out: &mut Vec<Piece>,
    ) {
        let kind = Kind::Unspecified;
        let pieces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            render_elements_from_surface_tree(renderer, surface, at, view.scale, 1.0, kind);
        let shape = shape.zip(self.programs.as_ref());
        // A closed menu keeps its region, but shows nothing
        if !pieces.is_empty() {
            match shape {
                Some((shape, programs)) => out.extend(
                    pieces
                        .into_iter()
                        .map(|piece| Cut::new(piece, shape, programs.cut.clone()).into()),
                ),
                None => out.extend(pieces.into_iter().map(Piece::from)),
            }
            let pane = self.behind(surface, at, view, whole);
            let shape = shape.map(|(shape, _)| shape);
            out.extend(pane.map(|pane| Piece::from(pane.cut(shape))));
        }
    }

    /// The glass of a surface once more, only at `part`: a bar laid on a
    /// window of glass takes the place of what is written there, and shows
    /// what the window shows. Blurring the window itself would tint the bar
    /// twice. `None` if the window is not glass there.
    pub fn again(
        &self,
        under: &Under,
        view: &View,
        id: Id,
        part: Rectangle<i32, Physical>,
    ) -> Option<Pane> {
        let pane = self.behind(&under.surface, under.at, view, under.whole)?;
        let covered = pane.parts.iter().any(|glass| glass.contains_rect(part));
        covered.then(|| Pane {
            id,
            look: CommitCounter::default(),
            shown: part,
            parts: vec![part],
            owner: false,
            ..pane
        })
    }

    fn behind(
        &self,
        surface: &WlSurface,
        at: Point<i32, Physical>,
        view: &View,
        whole: Option<Rectangle<i32, Logical>>,
    ) -> Option<Pane> {
        let (asked, kept) = with_states(surface, |states| {
            let mut cached = states
                .cached_state
                .get::<BackgroundEffectSurfaceCachedState>();
            let asked = cached.current().blur_region.as_ref().map(rects);
            (
                asked,
                states
                    .data_map
                    .get_or_insert(PerScreen::default)
                    .borrow_mut()
                    .entry(view.number)
                    .or_default()
                    .clone(),
            )
        });
        let parts = asked.or_else(|| whole.map(|all| vec![all]))?;
        if view.is_copy() && kept.borrow().textures.is_empty() {
            self.copies.borrow_mut().push(Rc::downgrade(&kept));
        }
        let parts = parts.iter().map(|r| placed(*r, at, view.scale)).collect();
        // One pane per surface, known again in the next picture
        self.pane(
            Id::from_wayland_resource(surface).namespaced(0),
            parts,
            kept,
        )
    }

    /// Glass at these places of the screen, its blur kept in `kept`.
    pub fn pane(&self, id: Id, parts: Vec<Rectangle<i32, Physical>>, kept: Shared) -> Option<Pane> {
        let programs = self.programs.clone()?;
        let around = parts
            .iter()
            .copied()
            .reduce(Rectangle::merge)
            .filter(|r| !r.is_empty())?;
        let mut look = DefaultHasher::new();
        for r in &parts {
            (r.loc.x, r.loc.y, r.size.w, r.size.h).hash(&mut look);
        }
        let place = Rectangle::new(
            around.loc - Point::from((MARGIN, MARGIN)),
            around.size + Size::from((2 * MARGIN, 2 * MARGIN)),
        );
        Some(Pane {
            id,
            look: CommitCounter::from(look.finish() as usize),
            place,
            shown: place,
            parts,
            shape: None,
            owner: true,
            kept,
            programs,
        })
    }
}

/// The rectangles of a region, without what was taken away again.
fn rects(region: &RegionAttributes) -> Vec<Rectangle<i32, Logical>> {
    let mut all = Vec::new();
    for (kind, rect) in &region.rects {
        match kind {
            RectangleKind::Add => all.push(*rect),
            RectangleKind::Subtract => all = Rectangle::subtract_rects_many(all, [*rect]),
        }
    }
    all
}

/// On the pixels of the screen. Rounds the edges and not the sizes, so
/// neighbours stay neighbours.
fn placed(
    r: Rectangle<i32, Logical>,
    at: Point<i32, Physical>,
    scale: f64,
) -> Rectangle<i32, Physical> {
    let px = |v: i32| (f64::from(v) * scale).round() as i32;
    let from = Point::from((px(r.loc.x), px(r.loc.y)));
    let to = Point::from((px(r.loc.x + r.size.w), px(r.loc.y + r.size.h)));
    Rectangle::from_extremities(at + from, at + to)
}

impl Programs {
    fn compile(renderer: &mut GlesRenderer) -> Result<Self, GlesError> {
        let blur = [
            UniformName::new("reach", UniformType::_2f),
            UniformName::new("up", UniformType::_1f),
        ];
        let glass = [
            UniformName::new("saturation", UniformType::_1f),
            UniformName::new("grain", UniformType::_1f),
            UniformName::new("area", UniformType::_4f),
            UniformName::new("corner", UniformType::_1f),
        ];
        let source = round::with_corners(include_str!("shaders/glass.frag"));
        Ok(Self {
            cut: round::cutter(renderer)?,
            blur: renderer
                .compile_custom_texture_shader(include_str!("shaders/blur.frag"), &blur)?,
            glass: renderer.compile_custom_texture_shader(source, &glass)?,
        })
    }

    /// Draw `from`, blurred by one step, all over `to`.
    fn step(
        &self,
        renderer: &mut GlesRenderer,
        from: &GlesTexture,
        to: &mut GlesTexture,
        up: bool,
    ) -> Result<(), GlesError> {
        let (all, size) = (Rectangle::from_size(from.size().to_f64()), to.size());
        let area = Rectangle::from_size(Size::<i32, Physical>::from((size.w, size.h)));
        // Half a pixel of the smaller of the two
        let small = if up { from.size() } else { size };
        let reach = [
            BLUR.reach * 0.5 / small.w as f32,
            BLUR.reach * 0.5 / small.h as f32,
        ];
        let values = [
            Uniform::new("reach", reach),
            Uniform::new("up", if up { 1.0f32 } else { 0.0 }),
        ];
        let mut target = renderer.bind(to)?;
        let mut frame = renderer.render(&mut target, area.size, Transform::Normal)?;
        let (turn, blur) = (Transform::Normal, Some(&self.blur));
        frame.render_texture_from_to(
            from,
            all,
            area,
            &[area],
            &[area],
            turn,
            1.0,
            blur,
            &values,
        )?;
        // The graphics card keeps the order itself
        frame.finish().map(drop)
    }
}

/// A window something is laid on.
pub struct Under {
    pub surface: WlSurface,
    pub at: Point<i32, Physical>,
    /// The part that is glass even if the program does not say so.
    pub whole: Option<Rectangle<i32, Logical>>,
}

/// One piece of glass in the picture.
#[derive(Debug)]
pub struct Pane {
    id: Id,
    /// Changes with its shape.
    look: CommitCounter,
    /// The glass and its margin: what is blurred.
    place: Rectangle<i32, Physical>,
    /// What it takes of the screen.
    shown: Rectangle<i32, Physical>,
    /// The glass itself, on the screen.
    parts: Vec<Rectangle<i32, Physical>>,
    /// The window it belongs to, if that has round corners.
    shape: Option<Shape>,
    /// It makes the blur; the others only show it once more.
    owner: bool,
    kept: Shared,
    programs: Programs,
}

/// The blur of one glass, for all who show it.
pub type Shared = Rc<RefCell<Kept>>;

/// A surface may lie on two screens at once.
type PerScreen = RefCell<HashMap<u64, Shared>>;

/// Kept from picture to picture, as long as nothing behind it changes.
#[derive(Debug, Default)]
pub struct Kept {
    /// Large to small. The first one is the finished blur.
    textures: Vec<GlesTexture>,
}

impl Kept {
    fn fit(
        &mut self,
        renderer: &mut GlesRenderer,
        size: Size<i32, Buffer>,
    ) -> Result<(), GlesError> {
        if self.textures.first().is_some_and(|t| t.size() == size) {
            return Ok(());
        }
        self.textures.clear();
        for step in 0..=STEPS {
            let half = Size::from(((size.w >> step).max(1), (size.h >> step).max(1)));
            self.textures
                .push(renderer.create_buffer(Fourcc::Abgr8888, half)?);
        }
        Ok(())
    }
}

impl Pane {
    fn cut(self, shape: Option<Shape>) -> Self {
        let mut look = DefaultHasher::new();
        for r in &self.parts {
            edges(*r).map(f32::to_bits).hash(&mut look);
        }
        shape.map(|s| s.corner.to_bits()).hash(&mut look);
        Self {
            look: CommitCounter::from(look.finish() as usize),
            shape,
            ..self
        }
    }

    /// The part of it on the screen.
    fn seen(&self, frame: &GlesFrame<'_, '_>) -> Option<Rectangle<i32, Physical>> {
        let screen = Rectangle::from_size(frame.output_size());
        self.place.intersection(screen).filter(|r| !r.is_empty())
    }
}

impl Element for Pane {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.look
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        let size = Size::<i32, Buffer>::from((self.shown.size.w, self.shown.size.h));
        Rectangle::from_size(size.to_f64())
    }

    fn geometry(&self, _: Scale<f64>) -> Rectangle<i32, Physical> {
        self.shown
    }

    fn is_framebuffer_effect(&self) -> bool {
        self.owner
    }
}

impl RenderElement<GlesRenderer> for Pane {
    /// Take what has been drawn so far, and blur it.
    fn capture_framebuffer(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        _: Rectangle<f64, Buffer>,
        _: Rectangle<i32, Physical>,
        _: &UserDataMap,
    ) -> Result<(), GlesError> {
        let textures = &mut self.kept.borrow_mut();
        let Some(seen) = self.seen(frame) else {
            return Ok(());
        };
        // As it lies in memory, which may be turned
        let from = frame
            .transformation()
            .transform_rect_in(seen, &frame.output_size());
        let size = Size::from((from.size.w, from.size.h));
        let mut target = {
            let mut guard = frame.renderer();
            textures.fit(guard.as_mut(), size)?;
            guard.as_mut().bind(&mut textures.textures[0])?
        };
        let to = Rectangle::from_size(from.size);
        // The graphics card keeps the order itself
        let _ = frame.blit_to(&mut target, from, to, TextureFilter::Linear)?;
        drop(target);

        let mut guard = frame.renderer();
        let textures = &mut textures.textures;
        for step in 0..STEPS {
            let (large, small) = textures.split_at_mut(step + 1);
            self.programs
                .step(guard.as_mut(), &large[step], &mut small[0], false)?;
        }
        for step in (0..STEPS).rev() {
            let (large, small) = textures.split_at_mut(step + 1);
            self.programs
                .step(guard.as_mut(), &small[0], &mut large[step], true)?;
        }
        Ok(())
    }

    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        _: Rectangle<f64, Buffer>,
        place: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _: &[Rectangle<i32, Physical>],
        _: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let Some(seen) = self.seen(frame) else {
            return Ok(());
        };
        let kept = self.kept.borrow();
        let Some(blurred) = kept.textures.first() else {
            return Ok(());
        };
        // Only the glass, not its margin, and only where the picture is new
        let mut fresh = Vec::new();
        for part in &self.parts {
            for new in damage {
                let new = Rectangle::new(new.loc + place.loc, new.size);
                let both = part.intersection(new).and_then(|r| r.intersection(seen));
                fresh.extend(both.map(|r| Rectangle::new(r.loc - seen.loc, r.size)));
            }
        }
        if fresh.is_empty() {
            return Ok(());
        }
        let solid = match self.shape {
            Some(shape) => shape.seen_from(seen.loc).uncut(&fresh),
            None => fresh.clone(),
        };
        let (area, corner) = match self.shape {
            Some(shape) => shape.in_memory(frame),
            None => round::EVERYWHERE,
        };
        let values = [
            Uniform::new("saturation", BLUR.saturation),
            Uniform::new("grain", BLUR.grain),
            Uniform::new("area", area),
            Uniform::new("corner", corner),
        ];
        let all = Rectangle::from_size(blurred.size().to_f64());
        let turn = frame.transformation().invert();
        let glass = Some(&self.programs.glass);
        frame.render_texture_from_to(
            blurred, all, seen, &fresh, &solid, turn, 1.0, glass, &values,
        )
    }
}
