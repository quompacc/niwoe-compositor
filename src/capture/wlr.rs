//! `wlr-screencopy-unstable-v1`: one copy of the screen, or of a part of
//! it, at a time. The screenshot tool of NIWOE and `wf-recorder` use it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use smithay::backend::allocator::Fourcc;
use smithay::output::Output;
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_frame_v1::{
    self, Flags, ZwlrScreencopyFrameV1,
};
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_manager_v1::{
    self, ZwlrScreencopyManagerV1,
};
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_shm::Format;
use smithay::reexports::wayland_server::{Client, DataInit, DisplayHandle, New, Resource};
use smithay::utils::{Logical, Physical, Rectangle, Size};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use super::{Seen, Source, Wanted, Who};
use crate::state::{State, is_trusted};

pub type Manager = ZwlrScreencopyManagerV1;

pub struct Global;

/// Belongs to one manager and all its frames.
#[derive(Default)]
pub struct Watcher(Seen);

pub struct Frame {
    seen: Seen,
    pointer: bool,
    /// The screen and the part of it, `None` if there is nothing to copy.
    part: Option<(Source, Rectangle<i32, Physical>)>,
    used: AtomicBool,
}

pub struct Asked {
    frame: ZwlrScreencopyFrameV1,
    damage: bool,
}

impl Asked {
    pub fn is_there(&self) -> bool {
        super::is_alive(&self.frame)
    }

    pub fn answer(self, size: Size<i32, Physical>, time: Option<Duration>) {
        let Some(time) = time else {
            return self.frame.failed();
        };
        self.frame.flags(Flags::empty());
        if self.damage {
            self.frame.damage(0, 0, size.w as u32, size.h as u32);
        }
        let seconds = time.as_secs();
        self.frame
            .ready((seconds >> 32) as u32, seconds as u32, time.subsec_nanos());
    }
}

impl GlobalDispatch2<Manager, State> for Global {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        manager: New<Manager>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(manager, Watcher::default());
    }

    fn can_view(&self, client: &Client) -> bool {
        is_trusted(client)
    }
}

impl State {
    /// The part of the screen a program asked for, in pixels.
    fn part_of(
        &self,
        output: &WlOutput,
        part: Option<Rectangle<i32, Logical>>,
    ) -> Option<(Source, Rectangle<i32, Physical>)> {
        let output = Output::from_resource(output)?;
        let at = self.monitor_of(&output)?;
        let source = Source::Screen(self.desk.places()[at].number);
        let all = Rectangle::from_size(self.capture_size(source)?);
        let Some(part) = part else {
            return Some((source, all));
        };
        let scale = output.current_scale().fractional_scale();
        let part = part.to_f64().to_physical(scale).to_i32_round();
        // Asked for as it is seen, copied as it lies in memory
        let turn = output.current_transform();
        let seen = turn.transform_size(all.size);
        let part = part.intersection(Rectangle::from_size(seen))?;
        let part = turn.invert().transform_rect_in(part, &seen);
        (!part.is_empty()).then_some((source, part))
    }
}

impl Dispatch2<Manager, State> for Watcher {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &Manager,
        request: zwlr_screencopy_manager_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use zwlr_screencopy_manager_v1::Request;
        let (frame, pointer, part) = match request {
            Request::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => (frame, overlay_cursor, state.part_of(&output, None)),
            Request::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output,
                x,
                y,
                width,
                height,
            } => {
                let sane = width > 0 && height > 0;
                let part = sane.then(|| Rectangle::new((x, y).into(), (width, height).into()));
                let part = part.and_then(|part| state.part_of(&output, Some(part)));
                (frame, overlay_cursor, part)
            }
            _ => return,
        };
        let data = Frame {
            seen: Arc::<AtomicU64>::clone(&self.0),
            pointer: pointer != 0,
            part,
            used: AtomicBool::new(false),
        };
        let frame = init.init(frame, data);
        let Some((_, part)) = part else {
            return frame.failed();
        };
        let (w, h) = (part.size.w as u32, part.size.h as u32);
        frame.buffer(Format::Xrgb8888, w, h, w * 4);
        if frame.version() >= 3 {
            frame.linux_dmabuf(Fourcc::Xrgb8888 as u32, w, h);
            frame.buffer_done();
        }
    }
}

impl Dispatch2<ZwlrScreencopyFrameV1, State> for Frame {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        frame: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        use zwlr_screencopy_frame_v1::{Error, Request};
        let (buffer, damage) = match request {
            Request::Copy { buffer } => (buffer, false),
            Request::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        if self.used.swap(true, Ordering::Relaxed) {
            return frame.post_error(Error::AlreadyUsed, "one copy for one frame");
        }
        let Some((source, part)) = self.part else {
            return;
        };
        let asked = Asked {
            frame: frame.clone(),
            damage,
        };
        let wanted = Wanted {
            source,
            pointer: self.pointer,
            part,
            buffer,
            seen: self.seen.clone(),
            who: Who::Wlr(asked),
        };
        state.want(wanted, !damage);
    }
}
