//! `ext-image-copy-capture-v1`: a lasting view of the screen or of one
//! window. Screen sharing (`xdg-desktop-portal-wlr`) uses it.

use std::sync::Weak;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::allocator::{Fourcc, Modifier};
use smithay::backend::drm::DrmNode;
use smithay::backend::renderer::Bind;
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_shm::Format;
use smithay::utils::{IsAlive, Physical, Rectangle, Size, Transform};
use smithay::wayland::foreign_toplevel_list::{
    ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
};
use smithay::wayland::image_capture_source::{
    ImageCaptureSource, ImageCaptureSourceHandler, OutputCaptureSourceHandler,
    OutputCaptureSourceState, ToplevelCaptureSourceHandler, ToplevelCaptureSourceState,
};
use smithay::wayland::image_copy_capture::{
    BufferConstraints, CaptureFailureReason, DmabufConstraints, Frame, FrameRef,
    ImageCopyCaptureHandler, ImageCopyCaptureState, Session, SessionRef,
};

use super::{Seen, Source, Wanted, Who};
use crate::state::State;

pub struct Asked {
    session: SessionRef,
    frame: Frame,
}

impl Asked {
    pub fn is_there(&self) -> bool {
        self.session.alive() && !self.frame.has_failed()
    }

    pub fn answer(self, size: Size<i32, Physical>, turn: Transform, time: Option<Duration>) {
        let Some(time) = time else {
            return self.frame.fail(CaptureFailureReason::BufferConstraints);
        };
        let all = Rectangle::from_size((size.w, size.h).into());
        self.frame.success(turn, vec![all], time);
    }
}

/// What is known of one session.
struct Watched {
    number: u64,
    seen: Seen,
    /// How many copies it got.
    copies: AtomicU64,
}

/// Something others get to see at the moment.
pub struct Shared {
    pub number: u64,
    pub source: Source,
    /// Copied by the program itself, without the desktop portal.
    pub direct: bool,
}

fn source_of(source: &ImageCaptureSource) -> Option<Source> {
    source.user_data().get::<Source>().copied()
}

impl State {
    fn constraints(&mut self, source: Source) -> Option<BufferConstraints> {
        let size = self.capture_size(source)?;
        Some(BufferConstraints {
            size: (size.w, size.h).into(),
            shm: vec![Format::Xrgb8888, Format::Argb8888],
            dma: self.dma_constraints(),
        })
    }

    /// Buffers that stay on the graphics card, if its driver tells how they
    /// lie there. Else they come back under another name than we gave, and
    /// would be refused: those copies go through memory.
    fn dma_constraints(&mut self) -> Option<DmabufConstraints> {
        let node = DrmNode::from_dev_id(self.node?).ok()?;
        let formats = Bind::<Dmabuf>::supported_formats(self.screen.renderer())?;
        let modifiers = |code: Fourcc| -> Vec<Modifier> {
            let of = formats.iter().filter(|f| f.code == code);
            let told = of.map(|f| f.modifier).filter(|m| *m != Modifier::Invalid);
            told.collect()
        };
        let formats = [Fourcc::Xrgb8888, Fourcc::Argb8888].map(|code| (code, modifiers(code)));
        let formats: Vec<_> = formats.into_iter().filter(|f| !f.1.is_empty()).collect();
        (!formats.is_empty()).then_some(DmabufConstraints { node, formats })
    }

    /// Tell those who watch of another size, and leave them if there is
    /// nothing more to see.
    pub fn check_sessions(&mut self) {
        let mut all = std::mem::take(&mut self.capture.sessions);
        all.retain(|session| {
            let Some(source) = source_of(&session.source()) else {
                return false;
            };
            let Some(size) = self.capture_size(source) else {
                return false;
            };
            let known = session.current_constraints();
            if known.is_none_or(|c| (c.size.w, c.size.h) != (size.w, size.h))
                && let Some(constraints) = self.constraints(source)
            {
                session.update_constraints(constraints);
            }
            true
        });
        self.capture.sessions = all;
    }

    /// What is shared. A single picture is not: it is over by now.
    pub fn shared(&self) -> impl Iterator<Item = Shared> {
        let recorders = self.capture.recorders.iter().filter_map(|watch| {
            let watch = watch.upgrade()?;
            Some(Shared {
                number: watch.number,
                source: watch.follows()?,
                direct: true,
            })
        });
        let sessions = self.capture.sessions.iter().filter_map(|session| {
            let watched = session.user_data().get::<Watched>()?;
            let lasts = watched.copies.load(Ordering::Relaxed) > 1;
            lasts.then_some(Shared {
                number: watched.number,
                source: source_of(&session.source())?,
                direct: false,
            })
        });
        sessions.chain(recorders)
    }

    /// The user ends it. Whether there was such a one.
    pub fn stop_sharing(&mut self, number: u64) -> bool {
        let mut recorders = self.capture.recorders.iter().filter_map(Weak::upgrade);
        if let Some(watch) = recorders.find(|watch| watch.number == number) {
            watch.stopped.store(true, Ordering::Relaxed);
            return true;
        }
        let before = self.capture.sessions.len();
        // Dropping a session tells its program
        self.capture.sessions.retain(|session| {
            let watched = session.user_data().get::<Watched>();
            watched.is_none_or(|w| w.number != number)
        });
        self.capture.sessions.len() < before
    }
}

impl ImageCopyCaptureHandler for State {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.capture.copies
    }

    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> {
        self.constraints(source_of(source)?)
    }

    fn new_session(&mut self, session: Session) {
        self.capture.last_session += 1;
        let number = self.capture.last_session;
        session
            .user_data()
            .insert_if_missing_threadsafe(|| Watched {
                number,
                seen: Seen::default(),
                copies: AtomicU64::new(0),
            });
        self.capture.sessions.push(session);
    }

    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        let source = source_of(&session.source());
        let (Some(source), Some(size)) = (source, session.current_constraints().map(|c| c.size))
        else {
            return frame.fail(CaptureFailureReason::Stopped);
        };
        let seen = session.user_data().get::<Watched>().map(|watched| {
            watched.copies.fetch_add(1, Ordering::Relaxed);
            watched.seen.clone()
        });
        let wanted = Wanted {
            source,
            pointer: session.draw_cursor(),
            part: Rectangle::from_size((size.w, size.h).into()),
            buffer: frame.buffer(),
            seen: seen.unwrap_or_default(),
            who: Who::Ext(Asked {
                session: session.clone(),
                frame,
            }),
        };
        self.want(wanted, false);
    }

    fn frame_aborted(&mut self, frame: FrameRef) {
        self.capture
            .waiting
            .retain(|w| !matches!(&w.who, Who::Ext(asked) if asked.frame == frame));
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        self.capture.sessions.retain(|known| *known != session);
    }
}

impl ImageCaptureSourceHandler for State {}

impl OutputCaptureSourceHandler for State {
    fn output_capture_source_state(&mut self) -> &mut OutputCaptureSourceState {
        &mut self.capture.screens
    }

    fn output_source_created(&mut self, source: ImageCaptureSource, output: &Output) {
        if let Some(at) = self.monitor_of(output) {
            let number = self.desk.places()[at].number;
            source
                .user_data()
                .insert_if_missing_threadsafe(|| Source::Screen(number));
        }
    }
}

impl ToplevelCaptureSourceHandler for State {
    fn toplevel_capture_source_state(&mut self) -> &mut ToplevelCaptureSourceState {
        &mut self.capture.windows
    }

    fn toplevel_source_created(&mut self, source: ImageCaptureSource, of: ForeignToplevelHandle) {
        let mut all = self.windows.iter();
        let found = all.find(|(_, k)| k.listed.as_ref().is_some_and(|l| l.matches(&of)));
        if let Some((id, _)) = found {
            let id = *id;
            source
                .user_data()
                .insert_if_missing_threadsafe(|| Source::Window(id));
        }
    }
}

impl ForeignToplevelListHandler for State {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.capture.list
    }
}
