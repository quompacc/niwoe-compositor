//! Everything the compositor knows while it runs.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use smithay::backend::renderer::ImportDma;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::WinitGraphicsBackend;
use smithay::desktop::{LayerSurface, PopupManager, Space, Window, layer_map_for_output};
use smithay::input::keyboard::XkbConfig;
use smithay::input::pointer::CursorImageStatus;
use smithay::input::{Seat, SeatState};
use smithay::output::Output;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction};
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::reexports::wayland_server::{Display, DisplayHandle};
use smithay::wayland::background_effect::BackgroundEffectState;
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::cursor_shape::CursorShapeManagerState;
use smithay::wayland::dmabuf::DmabufState;
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::idle_notify::IdleNotifierState;
use smithay::wayland::output::OutputManagerState;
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
use crate::desk::{Desk, Id, Moving, Rect, Resizing};
use crate::glass::Glass;
use crate::hud::Hud;
use crate::ipc::Ipc;
use crate::lock::Lock;
use crate::look::Look;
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
    pub events: LoopHandle<'static, Self>,
    pub socket: String,
    pub screen: Screen,
    pub output: Output,

    pub look: Look,
    pub desk: Desk,
    pub hud: Hud,
    pub glass: Glass,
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
    pub drawn_cursor: Option<Drawn>,
    pub capture: Capture,
    /// The device programs should draw with.
    pub node: Option<u64>,
    /// Something to be seen changed since the last picture.
    pub dirty: bool,
    /// The screen is off.
    pub asleep: bool,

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
    // Only have to stay alive
    _decoration: XdgDecorationState,
    _output: OutputManagerState,
    _viewporter: ViewporterState,
    _scale: FractionalScaleManagerState,
    _cursor: CursorShapeManagerState,
    _glass: BackgroundEffectState,
    _sandboxes: SecurityContextState,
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
        let look = Look::load();
        let keys = XkbConfig {
            layout: &look.keyboard.layout,
            ..XkbConfig::default()
        };
        seat.add_keyboard(keys, look.keyboard.delay, look.keyboard.rate)?;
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
            _decoration: XdgDecorationState::new::<Self>(&dh),
            _output: OutputManagerState::new_with_xdg_output::<Self>(&dh),
            _viewporter: ViewporterState::new::<Self>(&dh),
            _scale: FractionalScaleManagerState::new::<Self>(&dh),
            _cursor: CursorShapeManagerState::new::<Self>(&dh),
            _glass: BackgroundEffectState::new::<Self>(&dh),
            _sandboxes: SecurityContextState::new::<Self, _>(&dh, is_trusted),
        };

        let glass = Glass::new(screen.renderer());
        let capture = Capture::new(&dh);
        let mut space = Space::default();
        space.map_output(&output, (0, 0));
        let socket = listen(display, event_loop)?;
        let ipc = Ipc::listen(&socket, &event_loop.handle())?;
        let mut state = Self {
            started: Instant::now(),
            display: dh,
            signal: event_loop.get_signal(),
            events: event_loop.handle(),
            socket,
            screen,
            output,
            desk: Desk::new(1.0, 1.0),
            look,
            hud: Hud::default(),
            glass,
            held: None,
            windows: HashMap::new(),
            last_id: 0,
            space,
            popups: PopupManager::default(),
            on_layer: None,
            lock: Lock::default(),
            ipc,
            cursor: CursorImageStatus::default_named(),
            drawn_cursor: None,
            capture,
            node,
            dirty: true,
            asleep: false,
            seat,
            protocols,
        };
        state.desk.set_gap(state.look.gap);
        state.screen_changed();
        state.use_kept_screen();
        crate::look::follow(&event_loop.handle());
        Ok(state)
    }

    /// The size or scale of the output is another one, or the bars of the
    /// shell take another part of it.
    pub fn screen_changed(&mut self) {
        if let Some(rect) = self.space.output_geometry(&self.output) {
            let size = rect.size.to_f64();
            let screen = Rect::new(0.0, 0.0, size.w, size.h);
            let room = {
                let mut layers = layer_map_for_output(&self.output);
                layers.arrange();
                layers.non_exclusive_zone().to_f64()
            };
            let room = Rect::new(room.loc.x, room.loc.y, room.size.w, room.size.h);
            self.desk.set_screen(screen, room);
            self.resize_lock();
            self.arrange();
        }
    }

    /// The user changed something in the settings.
    pub fn set_look(&mut self, look: Look) {
        let before = std::mem::replace(&mut self.look, look);
        if before.keyboard != self.look.keyboard {
            self.set_keyboard();
        }
        if before.outputs != self.look.outputs {
            self.use_kept_screen();
        }
        self.hud.forget();
        self.drawn_cursor = None;
        self.desk.set_gap(self.look.gap);
        self.arrange();
    }

    fn set_keyboard(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let chosen = self.look.keyboard.clone();
        let keys = XkbConfig {
            layout: &chosen.layout,
            ..XkbConfig::default()
        };
        if let Err(error) = keyboard.set_xkb_config(self, keys) {
            tracing::warn!("no keyboard layout {}: {error}", chosen.layout);
        }
        keyboard.change_repeat_info(chosen.rate, chosen.delay);
    }

    /// Start a program on this desktop.
    pub fn spawn(&self, line: &str) {
        let mut words = line.split_whitespace();
        let Some(program) = words.next() else { return };
        let child = std::process::Command::new(program)
            .args(words)
            .env("WAYLAND_DISPLAY", &self.socket)
            .env("NIRI_SOCKET", self.ipc.path())
            .env("XCURSOR_THEME", &self.look.cursor.theme)
            .env("XCURSOR_SIZE", self.look.cursor.size.to_string())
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
}

/// Whether a program may see the screen, the clipboard history, the list of
/// windows, and place things over them. One in a sandbox has to ask the
/// user, by way of the desktop portal.
pub fn is_trusted(client: &smithay::reexports::wayland_server::Client) -> bool {
    client.get_data::<Client>().is_some_and(|c| !c.sandboxed)
}

impl State {
    fn take_program(&mut self, stream: std::os::unix::net::UnixStream, about: Client) {
        if let Err(error) = self.display.insert_client(stream, Arc::new(about)) {
            tracing::warn!("a program could not connect: {error}");
        }
    }
}

impl SecurityContextHandler for State {
    /// A sandbox opens a door of its own for the programs in it.
    fn context_created(&mut self, door: SecurityContextListenerSource, about: SecurityContext) {
        tracing::info!("a sandbox: {:?} {:?}", about.sandbox_engine, about.app_id);
        let added = self.events.insert_source(door, |stream, (), state| {
            let about = Client {
                sandboxed: true,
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
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}
