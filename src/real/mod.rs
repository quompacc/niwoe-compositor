//! The session of its own: the graphics card, mouse and keyboard belong to
//! the compositor, as long as its console is the one in front.
//!
//! One graphics card is used: the one the computer starts with, unless only
//! another one has a screen.

mod devices;
mod draw;
mod edid;
mod screens;
mod takeover;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Duration;

use smithay::backend::allocator::gbm::GbmDevice;
use smithay::backend::drm::{DrmDevice, DrmDeviceFd, DrmEvent};
use smithay::backend::egl::context::ContextPriority;
use smithay::backend::egl::{EGLContext, EGLDisplay};
use smithay::backend::input::InputEvent;
use smithay::backend::libinput::{LibinputInputBackend, LibinputSessionInterface};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::session::libseat::LibSeatSession;
use smithay::backend::session::{Event as SessionEvent, Session};
use smithay::backend::udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu};
use smithay::output::Output;
use smithay::reexports::calloop::EventLoop;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::input::{Device, Libinput};
use smithay::reexports::rustix::fs::OFlags;
use smithay::utils::DeviceFd;
use smithay::wayland::drm_syncobj::{DrmSyncobjState, supports_syncobj_eventfd};

use crate::state::{Screen, State};
use screens::Lit;

/// Before asking for the graphics card once more.
const AGAIN: Duration = Duration::from_secs(1);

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

    let card = choose_card(&seat)?;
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
    if state.is_blind() {
        return Err("none of the screens can be used".into());
    }
    let main = state.desk.places()[state.main_screen()].screen;
    let middle = (main.x + main.w / 2.0, main.y + main.h / 2.0);
    state.pointer_to(middle.into(), smithay::backend::input::InputTime::now());
    state.open_x11();
    state.light_numbers();
    tracing::info!("programs connect to {}", state.socket);
    for program in programs {
        state.spawn(program);
    }
    let ran = event_loop.run(None, &mut state, |state| {
        state.tidy();
        state.draw_screens();
        if state.dirty {
            state.signal.wakeup();
        }
        let _ = state.display.flush_clients();
    });
    if let Err(error) = ran {
        tracing::error!("the desktop ends: {error}");
        std::process::exit(1);
    }
    // Hands off the screens: else they would be put back as they were before
    // us, which takes NVIDIA three seconds, and the login wants them next
    if let Some(real) = state.real() {
        real.drm.pause();
    }
    Ok(())
}

fn choose_card(seat: &str) -> Result<PathBuf, Box<dyn Error>> {
    let first = primary_gpu(seat)?.ok_or("no graphics card")?;
    if has_screen(&first) {
        return Ok(first);
    }
    let other = all_gpus(seat)?.into_iter().find(|card| has_screen(card));
    Ok(other.unwrap_or(first))
}

/// Whether a screen is plugged into a card, such as `/dev/dri/card0`: its
/// plugs are `card0-DP-1` and the like.
fn has_screen(card: &Path) -> bool {
    let Some(name) = card.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let plugs = std::fs::read_dir(Path::new("/sys/class/drm").join(name));
    let plugs = plugs.into_iter().flatten().flatten();
    let ours = format!("{name}-");
    plugs
        .filter(|plug| plug.file_name().to_string_lossy().starts_with(&ours))
        .filter_map(|plug| std::fs::read_to_string(plug.path().join("status")).ok())
        .any(|status| status.trim() == "connected")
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
            (lit.waiting, lit.sent) = (false, None);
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
            tracing::error!("the graphics card did not come back: {error}");
            let timer = Timer::from_duration(AGAIN);
            let _ = self.events.insert_source(timer, |_, (), state| {
                if state.real().is_some_and(|real| real.session.is_active()) {
                    state.enter_console();
                }
                TimeoutAction::Drop
            });
            return;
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
