//! Copies of the screen and of single windows, for screenshots, recordings
//! and sharing. Two protocols ask for them (`wlr.rs`, `ext.rs`); the copy
//! itself is made here, once for both.
//!
//! Nothing is drawn for a watcher while nothing changes: whoever wants the
//! next picture waits here until there is one. While the session is locked
//! a copy of the screen shows the lock screen, and no window is copied.

mod ext;
mod private;
mod wlr;

use std::error::Error;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::surface::render_elements_from_surface_tree;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::{
    Bind, Blit, BufferType, ExportMem, Offscreen, Texture, TextureFilter, buffer_type,
};
use smithay::desktop::PopupManager;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_shm::Format;
use smithay::reexports::wayland_server::{DisplayHandle, Resource};
use smithay::utils::{Buffer, Clock, Monotonic, Physical, Point, Rectangle, Size, Transform};
use smithay::wayland::dmabuf::get_dmabuf;
use smithay::wayland::foreign_toplevel_list::ForeignToplevelListState;
use smithay::wayland::image_capture_source::{
    OutputCaptureSourceState, ToplevelCaptureSourceState,
};
use smithay::wayland::image_copy_capture::{ImageCopyCaptureState, Session};
use smithay::wayland::shm::with_buffer_contents_mut;

use crate::desk::Id;
use crate::monitors::View;
use crate::scene::Piece;
use crate::state::{State, is_trusted};
use crate::windows::Known;

pub use private::cover;

/// What copies are made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The number of a screen, see `desk::Place`.
    Screen(u64),
    Window(Id),
}

/// The last picture someone has seen, so that they get each one only once.
type Seen = Arc<AtomicU64>;

/// A copy somebody asked for.
struct Wanted {
    source: Source,
    pointer: bool,
    part: Rectangle<i32, Physical>,
    buffer: WlBuffer,
    seen: Seen,
    who: Who,
}

enum Who {
    Wlr(wlr::Asked),
    Ext(ext::Asked),
}

impl Who {
    fn is_there(&self) -> bool {
        match self {
            Self::Wlr(asked) => asked.is_there(),
            Self::Ext(asked) => asked.is_there(),
        }
    }

    fn answer(self, size: Size<i32, Physical>, turn: Transform, made: bool) {
        // Counted by the clock programs compare it with
        let time = Duration::from(Clock::<Monotonic>::new().now());
        match self {
            Self::Wlr(asked) => asked.answer(size, made.then_some(time)),
            Self::Ext(asked) => asked.answer(size, turn, made.then_some(time)),
        }
    }
}

pub struct Capture {
    /// Counts the pictures of all screens. The first one is 1, so that
    /// whoever has seen 0 gets a copy at once.
    picture: u64,
    waiting: Vec<Wanted>,
    /// Kept, since a recording needs one many times a second.
    texture: Option<GlesTexture>,
    sessions: Vec<Session>,
    last_session: u64,
    /// Programs that copy the screen on their own (`wlr.rs`).
    recorders: Vec<Weak<wlr::Watch>>,
    /// The numbers of what the shell knows to be shared.
    told: Vec<u64>,
    copies: ImageCopyCaptureState,
    screens: OutputCaptureSourceState,
    windows: ToplevelCaptureSourceState,
    pub list: ForeignToplevelListState,
}

impl Capture {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, wlr::Manager, _>(3, wlr::Global);
        Self {
            picture: 1,
            waiting: Vec::new(),
            texture: None,
            sessions: Vec::new(),
            last_session: 0,
            recorders: Vec::new(),
            told: Vec::new(),
            copies: ImageCopyCaptureState::new_with_filter::<State, _>(display, is_trusted),
            screens: OutputCaptureSourceState::new_with_filter::<State, _>(display, is_trusted),
            windows: ToplevelCaptureSourceState::new_with_filter::<State, _>(display, is_trusted),
            list: ForeignToplevelListState::new_with_filter::<State>(display, is_trusted),
        }
    }
}

impl State {
    /// The screen something is on.
    fn monitor_shown(&self, source: Source) -> Option<usize> {
        match source {
            Source::Screen(number) => {
                let mut all = self.desk.places().iter();
                all.position(|p| p.number == number)
            }
            Source::Window(id) => self.desk.get(id).map(crate::desk::Win::place),
        }
    }

    /// The number of its last picture.
    fn picture_of(&self, source: Source) -> u64 {
        let at = self.monitor_shown(source);
        at.map_or(1, |at| self.monitors[at].picture.max(1))
    }

    /// In the pixels of the screen. `None` if there is no such window.
    fn capture_size(&self, source: Source) -> Option<Size<i32, Physical>> {
        let output = self.output(self.monitor_shown(source)?);
        let size = match source {
            Source::Screen(_) => output.current_mode()?.size,
            Source::Window(id) => {
                let known = self.windows.get(&id).filter(|k| k.placed)?;
                let scale = output.current_scale().fractional_scale();
                let size = known.window.geometry().size.to_f64();
                size.to_physical(scale).to_i32_round()
            }
        };
        (size.w > 0 && size.h > 0).then_some(size)
    }

    /// Make the copy now, or with the next picture if this one is known.
    fn want(&mut self, wanted: Wanted, at_once: bool) {
        let known = wanted.seen.load(Ordering::Relaxed) == self.picture_of(wanted.source);
        if (known && !at_once) || self.is_secret(wanted.source) {
            self.capture.waiting.push(wanted);
        } else {
            self.fulfil(wanted);
        }
    }

    fn is_secret(&self, source: Source) -> bool {
        self.lock.is_closed() && matches!(source, Source::Window(_))
    }

    /// There is a new picture on a screen.
    pub fn capture_shown(&mut self, at: usize) {
        self.capture.picture += 1;
        self.monitors[at].picture = self.capture.picture;
        let all = std::mem::take(&mut self.capture.waiting);
        for wanted in all.into_iter().filter(|w| w.who.is_there()) {
            // What is gone is answered at once
            let on = self.monitor_shown(wanted.source).unwrap_or(at);
            if on != at || self.is_secret(wanted.source) {
                self.capture.waiting.push(wanted);
            } else {
                self.fulfil(wanted);
            }
        }
    }

    fn fulfil(&mut self, wanted: Wanted) {
        let made = self.copy(&wanted);
        let turn = self.capture_turn(wanted.source);
        if let Err(error) = &made {
            tracing::warn!("no copy of {:?}: {error}", wanted.source);
        }
        let picture = self.picture_of(wanted.source);
        wanted.seen.store(picture, Ordering::Relaxed);
        wanted.who.answer(wanted.part.size, turn, made.is_ok());
    }

    /// How a copy lies in memory: that of the screen like the screen itself.
    fn capture_turn(&self, source: Source) -> Transform {
        match source {
            Source::Screen(_) => self
                .monitor_shown(source)
                .map_or(Transform::Normal, |at| self.output(at).current_transform()),
            Source::Window(_) => Transform::Normal,
        }
    }

    fn copy(&mut self, wanted: &Wanted) -> Result<(), Box<dyn Error>> {
        let size = self.capture_size(wanted.source).ok_or("it is gone")?;
        if !Rectangle::from_size(size).contains_rect(wanted.part) {
            return Err("it has another size by now".into());
        }
        let view = self.view(self.monitor_shown(wanted.source).ok_or("it is gone")?);
        // Without this the screen would go on with the blur of the copy
        let view = view.for_copy();
        let pieces = match wanted.source {
            Source::Screen(_) => self.screen_copied(&view, wanted.pointer),
            Source::Window(id) if self.windows.get(&id).is_none_or(Known::is_private) => {
                vec![cover(Rectangle::from_size(size))]
            }
            Source::Window(id) => self.window_copied(&view, id, wanted.pointer),
        };
        let scale = view.scale;
        let turn = self.capture_turn(wanted.source);
        let ground = self.look.ground();
        let renderer = self.screen.renderer();
        let pixels = Size::<i32, Buffer>::from((size.w, size.h));
        let kept = self.capture.texture.take();
        let texture = match kept.filter(|t| t.size() == pixels) {
            Some(texture) => texture,
            None => renderer.create_buffer(Fourcc::Abgr8888, pixels)?,
        };
        let texture = self.capture.texture.insert(texture);
        let mut made = renderer.bind(texture)?;
        let mut damage = OutputDamageTracker::new(size, scale, turn);
        damage.render_output(renderer, &mut made, 0, &pieces, ground)?;

        let (from, to) = (wanted.part, Rectangle::from_size(wanted.part.size));
        match buffer_type(&wanted.buffer) {
            Some(BufferType::Shm) => {
                let from = Rectangle::new(
                    (from.loc.x, from.loc.y).into(),
                    (from.size.w, from.size.h).into(),
                );
                let copy = renderer.copy_framebuffer(&made, from, Fourcc::Xrgb8888)?;
                into_memory(renderer.map_texture(&copy)?, &wanted.buffer, from.size)?;
            }
            Some(BufferType::Dma) => {
                let mut target = get_dmabuf(&wanted.buffer)?.clone();
                let mut target = renderer.bind(&mut target)?;
                let filter = TextureFilter::Nearest;
                let done = renderer.blit(&made, &mut target, from, to, filter)?;
                // The reader does not wait for the graphics card by itself
                let _ = done.wait();
            }
            _ => return Err("not a buffer to copy into".into()),
        }
        Ok(())
    }

    fn screen_copied(&mut self, view: &View, pointer: bool) -> Vec<Piece> {
        let mut out = Vec::new();
        if pointer {
            self.whole_pointer(view, Point::default(), &mut out);
        }
        self.desktop_pieces(view, &mut out);
        out
    }

    /// A window by itself, with its menus. Its glass shows the ground. Also
    /// for our own small pictures, so it does not ask who may see it.
    pub fn window_copied(&mut self, view: &View, id: Id, pointer: bool) -> Vec<Piece> {
        let scale = view.scale;
        let mut out = Vec::new();
        let Some(known) = self.windows.get(&id) else {
            return out;
        };
        let (window, root) = (known.window.clone(), known.toplevel().wl_surface().clone());
        // Where it lies only counts while it is on the screen
        if pointer && let Some(at) = self.space.element_location(&window) {
            self.whole_pointer(view, view.px(at.to_f64()), &mut out);
        }
        let begin = window.geometry().loc;
        let renderer: &mut GlesRenderer = self.screen.renderer();
        let mut add = |surface: &_, at: Point<i32, smithay::utils::Logical>| {
            let at = at.to_f64().to_physical(scale).to_i32_round::<i32>();
            out.extend(render_elements_from_surface_tree::<_, Piece>(
                renderer,
                surface,
                at,
                scale,
                1.0,
                Kind::Unspecified,
            ));
        };
        for (popup, offset) in PopupManager::popups_for_surface(&root) {
            add(popup.wl_surface(), offset - popup.geometry().loc);
        }
        add(&root, Point::default() - begin);
        out
    }

    /// After every round of events: what is shared may have another size,
    /// or be gone.
    pub fn check_capture(&mut self) {
        self.capture.waiting.retain(|w| w.who.is_there());
        self.check_sessions();
        let shared: Vec<_> = self.shared().map(|s| s.number).collect();
        if shared != self.capture.told {
            self.capture.told = shared;
            self.ipc.stale = true;
        }
        let over = self.capture.sessions.is_empty() && self.capture.waiting.is_empty();
        if over && self.capture.texture.take().is_some() {
            self.glass.forget_copies();
        }
    }
}

/// Write rows of pixels into the memory of a program.
fn into_memory(
    pixels: &[u8],
    buffer: &WlBuffer,
    size: Size<i32, Buffer>,
) -> Result<(), Box<dyn Error>> {
    let row = size.w as usize * 4;
    with_buffer_contents_mut(buffer, |memory, length, about| {
        let fits = matches!(about.format, Format::Xrgb8888 | Format::Argb8888)
            && about.width >= size.w
            && about.height >= size.h
            && about.offset >= 0
            && about.stride as usize >= row;
        let (start, stride) = (about.offset as usize, about.stride as usize);
        let end = start + stride * (size.h as usize - 1) + row;
        if !fits || end > length || pixels.len() < row * size.h as usize {
            return Err("the buffer does not fit".into());
        }
        for (y, line) in pixels.chunks_exact(row).take(size.h as usize).enumerate() {
            // SAFETY: the end of the last row was checked to be inside
            unsafe {
                let to = memory.add(start + y * stride);
                std::ptr::copy_nonoverlapping(line.as_ptr(), to, row);
            }
        }
        Ok(())
    })?
}

/// Still wanted, as far as its owner is concerned.
fn is_alive(resource: &impl Resource) -> bool {
    resource.is_alive()
}
