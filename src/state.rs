//! Everything the compositor knows while it runs.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use smithay::backend::renderer::ImportDma;
use smithay::backend::renderer::element::Id as ElementId;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::WinitGraphicsBackend;
use smithay::desktop::{LayerSurface, PopupManager, Space, Window};
use smithay::input::keyboard::XkbConfig;
use smithay::input::pointer::CursorImageStatus;
use smithay::input::{Seat, SeatState};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{
    EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
};
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Display, DisplayHandle};
use smithay::utils::{Logical, Point};
use smithay::wayland::background_effect::BackgroundEffectState;
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::cursor_shape::CursorShapeManagerState;
use smithay::wayland::dmabuf::DmabufState;
use smithay::wayland::drm_syncobj::DrmSyncobjState;
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::idle_inhibit::IdleInhibitManagerState;
use smithay::wayland::idle_notify::IdleNotifierState;
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::pointer_constraints::PointerConstraintsState;
use smithay::wayland::relative_pointer::RelativePointerManagerState;
use smithay::wayland::security_context::{
    SecurityContext, SecurityContextHandler, SecurityContextListenerSource, SecurityContextState,
};
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::selection::ext_data_control;
use smithay::wayland::selection::primary_selection::PrimarySelectionState;
use smithay::wayland::selection::wlr_data_control;
use smithay::wayland::session_lock::SessionLockManagerState;
use smithay::wayland::shell::wlr_layer::WlrLayerShellState;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::socket::ListeningSocketSource;
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::xdg_activation::XdgActivationState;

use crate::capture::Capture;
use crate::cursor::Drawn;
use crate::desk::{Desk, Id, Moving, Resizing, SPACES};
use crate::glass::Glass;
use crate::hud::Hud;
use crate::ipc::Ipc;
use crate::lock::Lock;
use crate::look::Look;
use crate::monitors::Monitor;
use crate::previews::Previews;
use crate::real::Real;
use crate::round::Rings;
use crate::shadow::Shadows;
use crate::windows::Known;
use crate::x11::X11;

/// Bytes that may wait for a program that does not read. When they are full
/// it is cut off. The usual 4096 are not enough for a second of a fast mouse:
/// a program that was busy for so long was gone.
const WAITING: usize = 1024 * 1024;

/// Connections at once, of all programs and from one sandbox.
const PROGRAMS: usize = 1000;
const BOXED: usize = 100;

/// Where the picture goes.
pub enum Screen {
    /// A window on another desktop.
    Nested(Box<WinitGraphicsBackend<GlesRenderer>>),
    /// Nowhere, for tests.
    Hidden(Box<GlesRenderer>),
    /// The screens of the computer.
    Real(Box<Real>),
}

impl Screen {
    pub fn renderer(&mut self) -> &mut GlesRenderer {
        match self {
            Self::Nested(backend) => backend.renderer(),
            Self::Hidden(renderer) => renderer,
            Self::Real(real) => &mut real.renderer,
        }
    }
}

/// What the user holds with the mouse.
pub enum Held {
    Window(Moving),
    Edge(Resizing),
}

pub struct State {
    pub started: Instant,
    pub display: DisplayHandle,
    pub signal: LoopSignal,
    pub events: LoopHandle<'static, Self>,
    pub socket: String,
    pub screen: Screen,
    /// Never empty once it runs.
    pub monitors: Vec<Monitor>,

    pub look: Look,
    pub desk: Desk,
    pub hud: Hud,
    pub glass: Glass,
    pub shadows: Shadows,
    pub rings: Rings,
    pub previews: Previews,
    pub held: Option<Held>,
    pub windows: HashMap<Id, Known>,
    pub last_id: Id,
    /// The windows as Smithay sees them: it tells programs which output
    /// they are on.
    pub space: Space<Window>,
    pub popups: PopupManager,
    /// The surface of the shell that has the keyboard after a click on it.
    pub on_layer: Option<LayerSurface>,
    pub lock: Lock,
    pub ipc: Ipc,
    pub cursor: CursorImageStatus,
    pub drawn_cursors: Vec<Drawn>,
    pub capture: Capture,
    /// The device programs should draw with.
    pub node: Option<u64>,
    /// The mark of the place a held window would take.
    pub drop_mark: ElementId,
    /// Something to be seen changed.
    pub dirty: bool,
    /// The screens are off.
    pub asleep: bool,
    /// The computer goes to sleep, see `rest.rs`.
    pub resting: bool,
    /// How often it did.
    pub rests: u32,
    /// The key held down, if it does something again and again.
    pub repeating: Option<RegistrationToken>,
    /// Where a program that holds the pointer wants it afterwards.
    pub pointer_hint: Option<(WlSurface, Point<f64, Logical>)>,
    /// The keyboard went to another window.
    pub focus_left: bool,
    /// What the user did last.
    pub acts: crate::acts::Acts,
    /// The surfaces that keep the screens on.
    pub awake: Vec<WlSurface>,
    /// What nobody sees gets its beat soon.
    pub beating: bool,
    /// Held by every program that is connected, to count them.
    count: Arc<()>,
    pub x11: Option<X11>,

    pub seat: Seat<Self>,
    pub protocols: Protocols,
}

/// The state Smithay keeps for each protocol.
pub struct Protocols {
    pub compositor: CompositorState,
    pub xdg_shell: XdgShellState,
    pub shm: ShmState,
    pub dmabuf: DmabufState,
    pub seat: SeatState<State>,
    pub data_device: DataDeviceState,
    pub primary: PrimarySelectionState,
    pub activation: XdgActivationState,
    pub layers: WlrLayerShellState,
    pub lock: SessionLockManagerState,
    /// Tells the shell when nobody has touched anything for a while.
    pub idle: IdleNotifierState<State>,
    /// For the clipboard history of the shell.
    pub clipboard: ext_data_control::DataControlState,
    pub old_clipboard: wlr_data_control::DataControlState,
    /// Tells when a picture of a program is finished, if the card can.
    pub sync: Option<DrmSyncobjState>,
    // Only have to stay alive
    _decoration: XdgDecorationState,
    _output: OutputManagerState,
    _viewporter: ViewporterState,
    _scale: FractionalScaleManagerState,
    _cursor: CursorShapeManagerState,
    _glass: BackgroundEffectState,
    _hold: PointerConstraintsState,
    _relative: RelativePointerManagerState,
    _sandboxes: SecurityContextState,
    _awake: IdleInhibitManagerState,
}

impl State {
    pub fn new(
        event_loop: &EventLoop<'static, Self>,
        mut screen: Screen,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let display: Display<Self> = Display::new()?;
        let dh = display.handle();
        dh.set_default_max_buffer_size(WAITING);

        let mut dmabuf = DmabufState::new();
        let formats = screen.renderer().dmabuf_formats();
        let node = render_node(screen.renderer());
        if let Some(feedback) = node.and_then(|dev| {
            use smithay::wayland::dmabuf::DmabufFeedbackBuilder;
            DmabufFeedbackBuilder::new(dev, formats.clone())
                .build()
                .ok()
        }) {
            dmabuf.create_global_with_default_feedback::<Self>(&dh, &feedback);
        } else {
            dmabuf.create_global::<Self>(&dh, formats);
        }

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, "seat0");
        let look = Look::load();
        let (delay, rate) = (look.keyboard.delay, look.keyboard.rate);
        if let Err(error) = seat.add_keyboard(look.keyboard.keys(), delay, rate) {
            // Better another layout than no desktop
            tracing::warn!("no keyboard as {:?}: {error}", look.keyboard);
            seat.add_keyboard(XkbConfig::default(), delay, rate)?;
        }
        seat.add_pointer();

        let primary = PrimarySelectionState::new::<Self>(&dh);
        let protocols = Protocols {
            layers: WlrLayerShellState::new_with_filter::<Self, _>(&dh, is_trusted),
            lock: SessionLockManagerState::new::<Self, _>(&dh, is_trusted),
            clipboard: ext_data_control::DataControlState::new::<Self, _>(
                &dh,
                Some(&primary),
                is_trusted,
            ),
            old_clipboard: wlr_data_control::DataControlState::new::<Self, _>(
                &dh,
                Some(&primary),
                is_trusted,
            ),
            idle: IdleNotifierState::new(&dh, event_loop.handle()),
            compositor: CompositorState::new::<Self>(&dh),
            xdg_shell: XdgShellState::new::<Self>(&dh),
            shm: ShmState::new::<Self>(&dh, vec![]),
            dmabuf,
            seat: seat_state,
            data_device: DataDeviceState::new::<Self>(&dh),
            primary,
            activation: XdgActivationState::new::<Self>(&dh),
            sync: None,
            _decoration: XdgDecorationState::new::<Self>(&dh),
            _output: OutputManagerState::new_with_xdg_output::<Self>(&dh),
            _viewporter: ViewporterState::new::<Self>(&dh),
            _scale: FractionalScaleManagerState::new::<Self>(&dh),
            _cursor: CursorShapeManagerState::new::<Self>(&dh),
            _glass: BackgroundEffectState::new::<Self>(&dh),
            _hold: PointerConstraintsState::new::<Self>(&dh),
            _relative: RelativePointerManagerState::new::<Self>(&dh),
            _sandboxes: SecurityContextState::new::<Self, _>(&dh, is_trusted),
            _awake: IdleInhibitManagerState::new::<Self>(&dh),
        };

        let glass = Glass::new(screen.renderer());
        let shadows = Shadows::new(screen.renderer());
        let rings = Rings::new(screen.renderer());
        let capture = Capture::new(&dh);
        let socket = listen(display, event_loop)?;
        let ipc = Ipc::listen(&socket, &event_loop.handle())?;
        let mut state = Self {
            started: Instant::now(),
            display: dh,
            signal: event_loop.get_signal(),
            events: event_loop.handle(),
            socket,
            screen,
            monitors: Vec::new(),
            desk: Desk::new(1.0, 1.0),
            look,
            hud: Hud::default(),
            glass,
            shadows,
            rings,
            previews: Previews::default(),
            held: None,
            windows: HashMap::new(),
            last_id: 0,
            space: Space::default(),
            popups: PopupManager::default(),
            on_layer: None,
            lock: Lock::default(),
            ipc,
            cursor: CursorImageStatus::default_named(),
            drawn_cursors: Vec::new(),
            capture,
            node,
            drop_mark: ElementId::new(),
            dirty: true,
            asleep: false,
            resting: false,
            rests: 0,
            repeating: None,
            pointer_hint: None,
            focus_left: false,
            acts: Default::default(),
            awake: Vec::new(),
            beating: false,
            count: Arc::new(()),
            x11: None,
            seat,
            protocols,
        };
        state.use_desk_settings(None);
        crate::look::follow(&event_loop.handle());
        Ok(state)
    }

    /// The user changed something in the settings.
    pub fn set_look(&mut self, look: Look) {
        let before = std::mem::replace(&mut self.look, look);
        if before.keyboard != self.look.keyboard {
            self.set_keyboard();
        }
        if before.pointing != self.look.pointing {
            self.settle_devices();
        }
        if before.outputs != self.look.outputs {
            self.scan_screens();
            self.use_kept_screens();
        }
        self.hud.forget();
        self.drawn_cursors.clear();
        self.use_desk_settings(Some(&before));
        self.arrange();
    }

    /// What the settings say about windows and workspaces. What did not
    /// change stays as the user has it now.
    fn use_desk_settings(&mut self, before: Option<&Look>) {
        self.desk.set_gap(self.look.gap);
        if before.is_none_or(|b| b.side_by_side != self.look.side_by_side) {
            self.desk.arrange_all(self.look.side_by_side);
        }
        let names = &self.look.spaces;
        if before.is_none_or(|b| b.spaces != *names) {
            for space in 0..SPACES {
                self.desk.set_name(space, names.get(space).cloned());
            }
        }
    }

    fn set_keyboard(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let chosen = self.look.keyboard.clone();
        // Num Lock stays as it is
        let locks = keyboard.modifier_state();
        if let Err(error) = keyboard.set_xkb_config(self, chosen.keys()) {
            tracing::warn!("no keyboard as {chosen:?}: {error}");
        }
        keyboard.set_modifier_state(locks);
        self.show_lights(keyboard.led_state());
        keyboard.change_repeat_info(chosen.rate, chosen.delay);
    }

    /// Start a program on this desktop.
    pub fn spawn(&self, line: &str) {
        let mut words = line.split_whitespace();
        let Some(program) = words.next() else { return };
        let mut command = std::process::Command::new(program);
        command
            .args(words)
            .env("WAYLAND_DISPLAY", &self.socket)
            .env("NIRI_SOCKET", self.ipc.path())
            .env("XCURSOR_THEME", &self.look.cursor.theme)
            .env("XCURSOR_SIZE", self.look.cursor.size.to_string())
            .env_remove("XDG_ACTIVATION_TOKEN");
        match &self.x11 {
            Some(x11) => command.env("DISPLAY", &x11.display),
            None => command.env_remove("DISPLAY"),
        };
        if let Err(error) = crate::programs::start(command, || {}) {
            tracing::warn!("{program}: {error}");
        }
    }
}

/// The device programs should draw with.
fn render_node(renderer: &GlesRenderer) -> Option<u64> {
    use smithay::backend::egl::EGLDevice;
    use std::os::unix::fs::MetadataExt;
    let device = EGLDevice::device_for_display(renderer.egl_context().display()).ok()?;
    let path = device.render_device_path().ok()?;
    std::fs::metadata(path).ok().map(|m| m.rdev())
}

/// Take in programs, and everything they send.
fn listen(
    display: Display<State>,
    event_loop: &EventLoop<'static, State>,
) -> Result<String, Box<dyn std::error::Error>> {
    let socket = ListeningSocketSource::new_auto()?;
    let name = socket.socket_name().to_string_lossy().into_owned();
    event_loop
        .handle()
        .insert_source(socket, |stream, _, state| {
            state.take_program(stream, Client::default());
        })?;
    let source = Generic::new(display, Interest::READ, Mode::Level);
    event_loop
        .handle()
        .insert_source(source, |_, display, state| {
            // SAFETY: the display is not dropped here
            unsafe { display.get_mut().dispatch_clients(state)? };
            Ok(PostAction::Continue)
        })?;
    Ok(name)
}

/// What belongs to one program.
#[derive(Default)]
pub struct Client {
    pub compositor: CompositorClientState,
    /// It runs in a sandbox, such as Flatpak's.
    sandboxed: bool,
    /// Only held, see `State::take_program`.
    _counted: Vec<Arc<()>>,
}

impl Client {
    pub fn is_sandboxed(&self) -> bool {
        self.sandboxed
    }
}

/// Whether a program may see the screen, the clipboard history, the list of
/// windows, and place things over them. One in a sandbox has to ask the
/// user, by way of the desktop portal.
pub fn is_trusted(client: &smithay::reexports::wayland_server::Client) -> bool {
    client.get_data::<Client>().is_some_and(|c| !c.sandboxed)
}

impl State {
    fn take_program(&mut self, stream: std::os::unix::net::UnixStream, mut about: Client) {
        // Else one program could leave none for the others, and nobody could
        // even start the lock screen
        if Arc::strong_count(&self.count) > PROGRAMS {
            return tracing::warn!("too many programs");
        }
        about._counted.push(self.count.clone());
        if let Err(error) = self.display.insert_client(stream, Arc::new(about)) {
            tracing::warn!("a program could not connect: {error}");
        }
    }
}

impl SecurityContextHandler for State {
    /// A sandbox opens a door of its own for the programs in it.
    fn context_created(&mut self, door: SecurityContextListenerSource, about: SecurityContext) {
        tracing::info!("a sandbox: {:?} {:?}", about.sandbox_engine, about.app_id);
        let count = Arc::new(());
        let added = self.events.insert_source(door, move |stream, (), state| {
            if Arc::strong_count(&count) > BOXED {
                return tracing::warn!("too many connections from a sandbox");
            }
            let about = Client {
                sandboxed: true,
                _counted: vec![count.clone()],
                ..Client::default()
            };
            state.take_program(stream, about);
        });
        if let Err(error) = added {
            tracing::warn!("no door for a sandbox: {error}");
        }
    }
}

impl ClientData for Client {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, reason: DisconnectReason) {
        // A program that ends looks the same as one that was cut off for not
        // reading; one that broke the rules is worth a line.
        if let DisconnectReason::ProtocolError(error) = reason {
            tracing::warn!(
                "a program was cut off: {} ({}, code {})",
                error.message,
                error.object_interface,
                error.code
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
    use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
    use smithay::reexports::wayland_server::{
        Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New,
    };

    struct Nothing;

    impl GlobalDispatch<WlOutput, ()> for Nothing {
        fn bind(
            _: &mut Self,
            _: &DisplayHandle,
            _: &Client,
            new: New<WlOutput>,
            (): &(),
            init: &mut DataInit<'_, Self>,
        ) {
            init.init(new, ());
        }
    }

    impl Dispatch<WlOutput, ()> for Nothing {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &WlOutput,
            _: <WlOutput as smithay::reexports::wayland_server::Resource>::Request,
            (): &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }

    #[derive(Default)]
    struct Gone(AtomicBool);

    impl ClientData for Gone {
        fn initialized(&self, _: ClientId) {}
        fn disconnected(&self, _: ClientId, _: DisconnectReason) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    /// Whether a program is still connected that asked what there is and
    /// then reads nothing, while it is told `events` times.
    fn stays(waiting: Option<usize>, events: usize) -> bool {
        let mut display: Display<Nothing> = Display::new().unwrap();
        if let Some(waiting) = waiting {
            display.handle().set_default_max_buffer_size(waiting);
        }
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let gone = Arc::new(Gone::default());
        let mut dh = display.handle();
        dh.insert_client(ours, gone.clone()).unwrap();
        // wl_display.get_registry, as object 2
        for word in [1u32, 12 << 16 | 1, 2] {
            theirs.write_all(&word.to_ne_bytes()).unwrap();
        }
        display.dispatch_clients(&mut Nothing).unwrap();
        for _ in 0..events {
            dh.create_global::<Nothing, WlOutput, ()>(4, ());
            // Every movement of the mouse is sent at once.
            display.flush_clients().unwrap();
        }
        display.dispatch_clients(&mut Nothing).unwrap();
        !gone.0.load(Ordering::Relaxed)
    }

    #[test]
    fn a_program_that_is_busy_for_a_while_is_not_cut_off() {
        // As many as a mouse sends in some seconds.
        assert!(stays(Some(super::WAITING), 5000));
        assert!(!stays(None, 5000), "what the usual size does");
    }
}
