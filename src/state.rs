//! Everything the compositor knows while it runs.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use smithay::backend::renderer::ImportDma;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::WinitGraphicsBackend;
use smithay::desktop::{PopupManager, Space, Window};
use smithay::input::keyboard::XkbConfig;
use smithay::input::pointer::CursorImageStatus;
use smithay::input::{Seat, SeatState};
use smithay::output::Output;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{EventLoop, Interest, LoopSignal, Mode, PostAction};
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::reexports::wayland_server::{Display, DisplayHandle};
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::cursor_shape::CursorShapeManagerState;
use smithay::wayland::dmabuf::DmabufState;
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::selection::primary_selection::PrimarySelectionState;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::wayland::shm::ShmState;
use smithay::wayland::socket::ListeningSocketSource;
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::xdg_activation::XdgActivationState;

use crate::desk::{Desk, Id, Moving, Resizing};
use crate::hud::Hud;
use crate::windows::Known;

/// Where the picture goes.
pub enum Screen {
    /// A window on another desktop.
    Nested(Box<WinitGraphicsBackend<GlesRenderer>>),
    /// Nowhere, for tests.
    Hidden(Box<GlesRenderer>),
}

impl Screen {
    pub fn renderer(&mut self) -> &mut GlesRenderer {
        match self {
            Self::Nested(backend) => backend.renderer(),
            Self::Hidden(renderer) => renderer,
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
    pub socket: String,
    pub screen: Screen,
    pub output: Output,

    pub desk: Desk,
    pub hud: Hud,
    pub held: Option<Held>,
    pub windows: HashMap<Id, Known>,
    pub last_id: Id,
    /// The windows as Smithay sees them: it tells programs which output
    /// they are on.
    pub space: Space<Window>,
    pub popups: PopupManager,
    pub cursor: CursorImageStatus,
    /// Something to be seen changed since the last picture.
    pub dirty: bool,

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
    // Only have to stay alive
    _decoration: XdgDecorationState,
    _output: OutputManagerState,
    _viewporter: ViewporterState,
    _scale: FractionalScaleManagerState,
    _cursor: CursorShapeManagerState,
}

impl State {
    pub fn new(
        event_loop: &EventLoop<'static, Self>,
        mut screen: Screen,
        output: Output,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let display: Display<Self> = Display::new()?;
        let dh = display.handle();
        let _global = output.create_global::<Self>(&dh);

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
        let layout = keyboard_layout().unwrap_or_default();
        let keys = XkbConfig {
            layout: &layout,
            ..XkbConfig::default()
        };
        seat.add_keyboard(keys, 400, 30)?;
        seat.add_pointer();

        let protocols = Protocols {
            compositor: CompositorState::new::<Self>(&dh),
            xdg_shell: XdgShellState::new::<Self>(&dh),
            shm: ShmState::new::<Self>(&dh, vec![]),
            dmabuf,
            seat: seat_state,
            data_device: DataDeviceState::new::<Self>(&dh),
            primary: PrimarySelectionState::new::<Self>(&dh),
            activation: XdgActivationState::new::<Self>(&dh),
            _decoration: XdgDecorationState::new::<Self>(&dh),
            _output: OutputManagerState::new_with_xdg_output::<Self>(&dh),
            _viewporter: ViewporterState::new::<Self>(&dh),
            _scale: FractionalScaleManagerState::new::<Self>(&dh),
            _cursor: CursorShapeManagerState::new::<Self>(&dh),
        };

        let mut space = Space::default();
        space.map_output(&output, (0, 0));
        let mut state = Self {
            started: Instant::now(),
            display: dh,
            signal: event_loop.get_signal(),
            socket: listen(display, event_loop)?,
            screen,
            output,
            desk: Desk::new(1.0, 1.0),
            hud: Hud::default(),
            held: None,
            windows: HashMap::new(),
            last_id: 0,
            space,
            popups: PopupManager::default(),
            cursor: CursorImageStatus::default_named(),
            dirty: true,
            seat,
            protocols,
        };
        state.screen_changed();
        Ok(state)
    }

    /// The size or scale of the output is another one.
    pub fn screen_changed(&mut self) {
        if let Some(rect) = self.space.output_geometry(&self.output) {
            let size = rect.size.to_f64();
            self.desk.set_screen(size.w, size.h);
            self.arrange();
        }
    }

    /// Start a program on this desktop.
    pub fn spawn(&self, line: &str) {
        let mut words = line.split_whitespace();
        let Some(program) = words.next() else { return };
        let child = std::process::Command::new(program)
            .args(words)
            .env("WAYLAND_DISPLAY", &self.socket)
            .env_remove("DISPLAY")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .spawn();
        match child {
            // Someone has to wait for it, or it stays behind as a zombie
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(error) => tracing::warn!("{program}: {error}"),
        }
    }
}

/// The layout chosen in the settings of NIWOE.
fn keyboard_layout() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let text = std::fs::read_to_string(format!("{home}/.config/niwoe/config.toml")).ok()?;
    let line = text
        .lines()
        .find_map(|l| l.strip_prefix("keyboard_layout"))?;
    let name = line.split('"').nth(1)?;
    // Without a layout of that name there would be no keyboard at all
    let known = std::path::Path::new("/usr/share/X11/xkb/symbols").join(name);
    (!name.is_empty() && known.is_file()).then(|| name.to_owned())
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
            let data = Arc::new(Client::default());
            if let Err(error) = state.display.insert_client(stream, data) {
                tracing::warn!("a program could not connect: {error}");
            }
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
}

impl ClientData for Client {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}
