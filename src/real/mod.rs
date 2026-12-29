//! The session of its own: the graphics card, mouse and keyboard belong to
//! the compositor, as long as its console is the one in front.
//!
//! One graphics card is used, the one the computer starts with.

mod devices;
mod draw;
mod edid;
mod screens;
mod takeover;

use std::error::Error;

use smithay::backend::allocator::gbm::GbmDevice;
use smithay::backend::drm::{DrmDevice, DrmDeviceFd, DrmEvent};
use smithay::backend::egl::context::ContextPriority;
use smithay::backend::egl::{EGLContext, EGLDisplay};
use smithay::backend::input::InputEvent;
use smithay::backend::libinput::{LibinputInputBackend, LibinputSessionInterface};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::session::libseat::LibSeatSession;
use smithay::backend::session::{Event as SessionEvent, Session};
use smithay::backend::udev::{UdevBackend, UdevEvent, primary_gpu};
use smithay::output::Output;
use smithay::reexports::calloop::EventLoop;
use smithay::reexports::input::{Device, Libinput};
use smithay::reexports::rustix::fs::OFlags;
use smithay::utils::DeviceFd;
use smithay::wayland::drm_syncobj::{DrmSyncobjState, supports_syncobj_eventfd};

use crate::state::{Screen, State};
use screens::Lit;

pub struct Real {
    pub renderer: GlesRenderer,
    session: LibSeatSession,
    drm: DrmDevice,
    gbm: GbmDevice<DrmDeviceFd>,
    input: Libinput,
    devices: Vec<Device>,
    /// The screens with a picture.
    lit: Vec<Lit>,
    /// Those the user switched off.
    pub off: Vec<Output>,
}

pub fn run(programs: &[String]) -> Result<(), Box<dyn Error>> {
    let mut event_loop: EventLoop<State> = EventLoop::try_new()?;
    let events = event_loop.handle();
    let (mut session, console) = LibSeatSession::new()?;
    let seat = session.seat();

    let card = primary_gpu(&seat)?.ok_or("no graphics card")?;
    tracing::info!("graphics card {}", card.display());
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    let fd = DrmDeviceFd::new(DeviceFd::from(session.open(&card, flags)?));
    // The screens stay on, see `takeover`
    let (drm, vblanks) = DrmDevice::new(fd.clone(), false)?;
    tracing::info!("graphics card open");
    let gbm = GbmDevice::new(fd.clone())?;
    // SAFETY: display and context are used on this thread only
    let renderer = unsafe {
        let display = EGLDisplay::new(gbm.clone())?;
        let context = EGLContext::new_with_priority(&display, ContextPriority::High)?;
        GlesRenderer::new(context)?
    };

    tracing::info!("ready to draw");

    let mut input =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    if input.udev_assign_seat(&seat).is_err() {
        return Err("no mouse and keyboard".into());
    }
    let real = Real {
        renderer,
        session,
        drm,
        gbm,
        input: input.clone(),
        devices: Vec::new(),
        lit: Vec::new(),
        off: Vec::new(),
    };
    let card = real.drm.device_id();
    let mut state = State::new(&event_loop, Screen::Real(Box::new(real)))?;
    if supports_syncobj_eventfd(&fd) {
        let sync = DrmSyncobjState::new::<State>(&state.display, fd);
        state.protocols.sync = Some(sync);
    }

    events.insert_source(
        LibinputInputBackend::new(input),
        |event, (), state| match event {
            InputEvent::DeviceAdded { device } => state.add_device(device),
            InputEvent::DeviceRemoved { device } => state.remove_device(&device),
            event => state.input(event),
        },
    )?;
    events.insert_source(vblanks, |event, _, state| match event {
        DrmEvent::VBlank(crtc) => state.vblank(crtc),
        DrmEvent::Error(error) => tracing::warn!("graphics card: {error}"),
    })?;
    events.insert_source(console, |event, (), state| match event {
        SessionEvent::PauseSession => state.leave_console(),
        SessionEvent::ActivateSession => state.enter_console(),
    })?;
    events.insert_source(UdevBackend::new(&seat)?, move |event, _, state| {
        // A screen was plugged in or out
        if matches!(event, UdevEvent::Changed { device_id } if device_id == card) {
            state.scan_screens();
        }
    })?;

    tracing::info!("looking for screens");
    state.scan_screens();
    let main = state.desk.places()[state.main_screen()].screen;
    let middle = (main.x + main.w / 2.0, main.y + main.h / 2.0);
    state.pointer_to(middle.into(), smithay::backend::input::InputTime::now());
    state.open_x11();
    state.light_numbers();
    tracing::info!("programs connect to {}", state.socket);
    for program in programs {
        state.spawn(program);
    }
    event_loop.run(None, &mut state, |state| {
        state.tidy();
        state.draw_screens();
        if state.dirty {
            state.signal.wakeup();
        }
        let _ = state.display.flush_clients();
    })?;
    // Hands off the screens: else they would be put back as they were before
    // us, which takes NVIDIA three seconds, and the login wants them next
    if let Some(real) = state.real() {
        real.drm.pause();
    }
    Ok(())
}

impl State {
    fn real(&mut self) -> Option<&mut Real> {
        match &mut self.screen {
            Screen::Real(real) => Some(real),
            _ => None,
        }
    }

    /// Go to another console of the computer.
    pub fn go_to_console(&mut self, number: i32) {
        if let Some(real) = self.real()
            && let Err(error) = real.session.change_vt(number)
        {
            tracing::warn!("no console {number}: {error}");
        }
    }

    /// Another console is in front: nothing may be touched until it is back.
    fn leave_console(&mut self) {
        let Some(real) = self.real() else { return };
        real.input.suspend();
        real.drm.pause();
        for lit in &mut real.lit {
            lit.waiting = false;
        }
        self.held = None;
        self.stop_repeat();
    }

    fn enter_console(&mut self) {
        let Some(real) = self.real() else { return };
        if real.input.resume().is_err() {
            tracing::error!("mouse and keyboard did not come back");
        }
        if let Err(error) = real.drm.activate(false) {
            return tracing::error!("the graphics card did not come back: {error}");
        }
        for lit in &mut real.lit {
            lit.forget();
        }
        // Screens may have come and gone meanwhile
        self.scan_screens();
        self.touched();
        self.dirty = true;
    }
}
