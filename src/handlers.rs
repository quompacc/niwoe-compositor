//! What programs ask for, protocol by protocol.

use std::time::Duration;

use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::renderer::ImportDma;
use smithay::backend::renderer::utils::on_commit_buffer_handler;
use smithay::desktop::{PopupKind, find_popup_root_surface, get_popup_toplevel_coords};
use smithay::input::dnd::{DnDGrab, DndGrabHandler, GrabType, Source};
use smithay::input::keyboard::LedState;
use smithay::input::pointer::{CursorImageStatus, Focus};
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as Decoration;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_seat::WlSeat;
use smithay::reexports::wayland_server::protocol::wl_subcompositor::Error as SubsurfaceError;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{Client as WlClient, Resource};
use smithay::utils::{Rectangle, Serial};
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::{
    CompositorClientState, CompositorHandler, CompositorState, get_children, get_parent,
    is_sync_subsurface,
};
use smithay::wayland::dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier};
use smithay::wayland::fractional_scale::{FractionalScaleHandler, with_fractional_scale};
use smithay::wayland::idle_notify::{IdleNotifierHandler, IdleNotifierState};
use smithay::wayland::output::OutputHandler;
use smithay::wayland::selection::SelectionHandler;
use smithay::wayland::selection::data_device::{
    DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler, set_data_device_focus,
};
use smithay::wayland::selection::{ext_data_control, wlr_data_control};
use smithay::wayland::selection::primary_selection::{
    PrimarySelectionHandler, PrimarySelectionState, set_primary_focus,
};
use smithay::wayland::shell::xdg::decoration::XdgDecorationHandler;
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
};
use smithay::wayland::shm::{ShmHandler, ShmState};
use smithay::input::tablet::TabletSeatHandler;
use smithay::wayland::xdg_activation::{
    XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
};

use crate::desk::{Edges, Mode};
use crate::hold::root;
use crate::state::{Client, State};

/// So long after a click a program may still come forward.
const TOKEN: Duration = Duration::from_secs(10);

/// So deep surfaces and menus may lie in each other. Smithay follows them by
/// recursion: without an end a program could take the whole session down.
const LEVELS: usize = 32;

/// Whether the tree that `surface` has just become a part of is too deep.
/// It may grow from either end, so what is below counts as well.
fn is_too_deep(surface: &WlSurface) -> bool {
    let above = std::iter::successors(Some(surface.clone()), get_parent);
    let mut levels = above.take(LEVELS + 1).count();
    let mut level = get_children(surface);
    while !level.is_empty() && levels <= LEVELS {
        levels += 1;
        level = level.iter().flat_map(get_children).collect();
    }
    levels > LEVELS
}

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.protocols.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a WlClient) -> &'a CompositorClientState {
        // Every client is inserted with this data
        &client.get_data::<Client>().expect("our client").compositor
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        crate::fences::watch(surface);
    }

    fn new_subsurface(&mut self, surface: &WlSurface, _: &WlSurface) {
        if is_too_deep(surface) {
            tracing::warn!("a program put surfaces into each other without end");
            surface.post_error(SubsurfaceError::BadSurface, "too many levels");
        }
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.ipc.stale = true;
        self.popups.commit(surface);
        if let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(surface)
            && !popup.is_initial_configure_sent()
        {
            let _ = popup.send_configure();
        }
        if is_sync_subsurface(surface) {
            return;
        }
        let root = root(surface);
        if self.lock_committed(&root) {
            // It has no place to be found
        } else if let Some(id) = self.id_of(&root) {
            self.committed(id);
            self.drawn(id);
            return;
        } else {
            self.layer_committed(&root);
        }
        self.dirty = true;
    }
}

impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.protocols.xdg_shell
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.add(surface);
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.id_of(surface.wl_surface()) {
            self.remove(id);
        }
    }

    fn title_changed(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.id_of(surface.wl_surface()) {
            self.name_window(id);
            self.ipc.stale = true;
        }
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        self.title_changed(surface);
    }

    fn new_popup(&mut self, surface: PopupSurface, _: PositionerState) {
        let above = |popup: &PopupSurface| {
            let found = self.popups.find_popup(&popup.get_parent_surface()?)?;
            match found {
                PopupKind::Xdg(popup) => Some(popup),
                PopupKind::InputMethod(_) => None,
            }
        };
        if std::iter::successors(Some(surface.clone()), above).count() > LEVELS {
            tracing::warn!("a program opened menus from menus without end");
            let wrong = surface.wl_surface();
            return wrong.post_error(SubsurfaceError::BadSurface, "too many levels");
        }
        self.keep_on_screen(&surface);
        let _ = self.popups.track_popup(PopupKind::Xdg(surface));
    }

    fn reposition_request(&mut self, popup: PopupSurface, to: PositionerState, token: u32) {
        popup.with_pending_state(|state| {
            state.geometry = to.get_geometry();
            state.positioner = to;
        });
        self.keep_on_screen(&popup);
        popup.send_repositioned(token);
    }

    // Menus close on a press elsewhere, see `input.rs`
    fn grab(&mut self, popup: PopupSurface, _: WlSeat, _: Serial) {
        if self.lock.is_closed() {
            popup.send_popup_done();
        }
    }

    fn move_request(&mut self, surface: ToplevelSurface, _: WlSeat, serial: Serial) {
        if self.is_pressed_on(&surface, serial)
            && let Some(id) = self.id_of(surface.wl_surface())
        {
            self.hold_window(id, serial);
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _: WlSeat,
        serial: Serial,
        edge: ResizeEdge,
    ) {
        use ResizeEdge as E;
        let edges = Edges {
            left: matches!(edge, E::Left | E::TopLeft | E::BottomLeft),
            right: matches!(edge, E::Right | E::TopRight | E::BottomRight),
            top: matches!(edge, E::Top | E::TopLeft | E::TopRight),
            bottom: matches!(edge, E::Bottom | E::BottomLeft | E::BottomRight),
        };
        if self.is_pressed_on(&surface, serial)
            && let Some(id) = self.id_of(surface.wl_surface())
        {
            self.hold_edge(id, edges, serial);
        }
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.place(&surface, Mode::Filled);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.leave(&surface, Mode::Filled);
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, on: Option<WlOutput>) {
        if let (Some(id), Some(on)) = (self.id_of(surface.wl_surface()), &on) {
            let to = self.monitor_asked(Some(on));
            self.desk.move_over(id, to);
        }
        self.place(&surface, Mode::Fullscreen);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        self.leave(&surface, Mode::Fullscreen);
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.id_of(surface.wl_surface()) {
            self.desk.minimize(id);
            self.arrange();
        }
    }
}

impl State {
    /// Whether the button this program was told of is still held. Else its
    /// window would hang on the pointer, and any program could take the mouse.
    fn is_pressed_on(&self, top: &ToplevelSurface, serial: Serial) -> bool {
        let pointer = self.seat.get_pointer().filter(|p| p.has_grab(serial));
        let start = pointer.and_then(|p| p.grab_start_data());
        let on = start.and_then(|start| start.focus);
        on.is_some_and(|(surface, _)| surface.id().same_client_as(&top.wl_surface().id()))
    }

    /// Whether the user works with this program, by mouse or keyboard.
    fn is_in_use(&self, client: &ClientId) -> bool {
        let keys = self.seat.get_keyboard().and_then(|k| k.current_focus());
        let mouse = self.seat.get_pointer().and_then(|p| p.current_focus());
        let mut both = keys.into_iter().chain(mouse);
        both.any(|s| s.client().is_some_and(|c| c.id() == *client))
    }

    fn set_bare(&mut self, top: &ToplevelSurface, bare: bool) {
        let id = self.id_of(top.wl_surface());
        if let Some(known) = id.and_then(|id| self.windows.get_mut(&id)) {
            known.bare = bare;
        }
    }

    fn place(&mut self, surface: &ToplevelSurface, mode: Mode) {
        if let Some(id) = self.id_of(surface.wl_surface()) {
            self.desk.set_mode(id, mode);
            if let Some(known) = self.windows.get_mut(&id).filter(|k| !k.placed) {
                known.wish = mode;
            }
        }
        self.arrange();
        // The protocol asks for an answer even when nothing changes
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    /// The program no longer wants `mode`. GTK says so before every move,
    /// whatever its window is: one at a side has to stay there until the
    /// hand takes it, or it is held at the wrong place.
    fn leave(&mut self, surface: &ToplevelSurface, mode: Mode) {
        let id = self.id_of(surface.wl_surface());
        let known = id.and_then(|id| Some((id, self.windows.get(&id)?)));
        let has = known.is_some_and(|(id, known)| match known.placed {
            true => self.desk.has_mode(id, mode),
            false => known.wish == mode,
        });
        if has {
            self.place(surface, Mode::Free);
        } else if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    /// Menus turn round at the border of the screen.
    fn keep_on_screen(&self, popup: &PopupSurface) {
        let kind = PopupKind::Xdg(popup.clone());
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        let known = self.id_of(&root).and_then(|id| self.windows.get(&id));
        let place = known.and_then(|k| self.space.element_geometry(&k.window));
        let place = place.or_else(|| self.layer_place(&root));
        let Some(place) = place else { return };
        let screen = self.desk.places()[self.monitor_of_surface(&root)].screen;
        let mut room = Rectangle::new(
            (screen.x as i32, screen.y as i32).into(),
            (screen.w as i32, screen.h as i32).into(),
        );
        room.loc -= get_popup_toplevel_coords(&kind);
        room.loc -= place.loc;
        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(room);
        });
    }
}

/// Programs draw no title bar of their own where they can do without.
impl XdgDecorationHandler for State {
    fn new_decoration(&mut self, top: ToplevelSurface) {
        self.set_bare(&top, true);
        top.with_pending_state(|state| state.decoration_mode = Some(Decoration::ServerSide));
    }

    fn request_mode(&mut self, top: ToplevelSurface, asked: Decoration) {
        // Who asks for the frame has buttons of its own; ours would cover them
        self.set_bare(&top, asked != Decoration::ClientSide);
        top.with_pending_state(|state| state.decoration_mode = Some(Decoration::ServerSide));
        if top.is_initial_configure_sent() {
            top.send_configure();
        }
    }

    fn unset_mode(&mut self, top: ToplevelSurface) {
        self.request_mode(top, Decoration::ServerSide);
    }

    fn decoration_destroyed(&mut self, top: ToplevelSurface) {
        self.set_bare(&top, false);
    }
}

impl SeatHandler for State {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.protocols.seat
    }

    fn cursor_image(&mut self, _: &Seat<Self>, image: CursorImageStatus) {
        self.cursor = image;
        self.dirty = true;
        self.show_cursor();
    }

    fn led_state_changed(&mut self, _: &Seat<Self>, lights: LedState) {
        self.show_lights(lights);
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let client = focused.and_then(|s| self.display.get_client(s.id()).ok());
        set_data_device_focus(&self.display, seat, client.clone());
        set_primary_focus(&self.display, seat, client);
        self.focus_left = true;
        self.ipc.stale = true;
    }
}

/// Whether the user worked with the program a token was made for.
struct InUse(bool);

impl XdgActivationHandler for State {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.protocols.activation
    }

    /// A program may bring another one forward if the user works with it.
    /// The number of the input alone proves nothing: anybody can make one up.
    /// What runs outside a sandbox could do it by other ways as well.
    fn token_created(&mut self, _: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        let fresh = |data: &XdgActivationTokenData| data.timestamp.elapsed() < TOKEN;
        self.protocols
            .activation
            .retain_tokens(|_, data| fresh(data));
        let Some(id) = data.client_id.filter(|_| data.serial.is_some()) else {
            return false;
        };
        let client = self.display.backend_handle().get_client_data(id.clone());
        let in_use = self.is_in_use(&id);
        data.user_data
            .insert_if_missing_threadsafe(|| InUse(in_use));
        let boxed = client.is_ok_and(|c| {
            let c = c.downcast_arc::<Client>();
            c.is_ok_and(|c| c.is_sandboxed())
        });
        !boxed || in_use
    }

    /// A program wants to come forward, such as the browser for a link.
    fn request_activation(
        &mut self,
        _: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        let Some(id) = self.id_of(&surface) else {
            return;
        };
        if data.timestamp.elapsed() >= TOKEN {
            return;
        }
        // Only what the user just caused may take the focus. Programs also
        // make themselves a token when they start.
        let sent = data.user_data.get::<InUse>().is_some_and(|used| used.0);
        let invited = sent && !self.acts.typed_since(data.timestamp);
        let may = invited || self.may_take_keys(id);
        let Some(known) = self.windows.get_mut(&id) else {
            return;
        };
        if !known.placed {
            known.invited |= invited;
        } else if may {
            self.desk.raise(id);
            self.arrange();
        } else {
            known.waiting = true;
            self.ipc.stale = true;
        }
    }
}

impl IdleNotifierHandler for State {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.protocols.idle
    }
}

impl DmabufHandler for State {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.protocols.dmabuf
    }

    fn dmabuf_imported(&mut self, _: &DmabufGlobal, buffer: Dmabuf, notifier: ImportNotifier) {
        if self.screen.renderer().import_dmabuf(&buffer, None).is_ok() {
            let _ = notifier.successful::<Self>();
        } else {
            notifier.failed();
        }
    }
}

impl FractionalScaleHandler for State {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let root = root(&surface);
        let output = self.output(self.monitor_of_surface(&root));
        let scale = output.current_scale().fractional_scale();
        smithay::wayland::compositor::with_states(&surface, |states| {
            with_fractional_scale(states, |s| s.set_preferred_scale(scale));
        });
    }
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, _: &WlBuffer) {}
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.protocols.shm
    }
}

impl SelectionHandler for State {
    type SelectionUserData = ();
}

impl DataDeviceHandler for State {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        &mut self.protocols.data_device
    }
}

impl PrimarySelectionHandler for State {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        &mut self.protocols.primary
    }
}

impl ext_data_control::DataControlHandler for State {
    fn data_control_state(&mut self) -> &mut ext_data_control::DataControlState {
        &mut self.protocols.clipboard
    }
}

impl wlr_data_control::DataControlHandler for State {
    fn data_control_state(&mut self) -> &mut wlr_data_control::DataControlState {
        &mut self.protocols.old_clipboard
    }
}

impl DndGrabHandler for State {}

impl WaylandDndGrabHandler for State {
    fn dnd_requested<S: Source>(
        &mut self,
        source: S,
        _: Option<WlSurface>,
        seat: Seat<Self>,
        serial: Serial,
        kind: GrabType,
    ) {
        let pointer = seat.get_pointer().filter(|_| kind == GrabType::Pointer);
        let Some((pointer, start)) = pointer.and_then(|p| Some((p.clone(), p.grab_start_data()?)))
        else {
            return source.cancel();
        };
        let grab = DnDGrab::new_pointer(&self.display, start, source, seat);
        pointer.set_grab(self, grab, serial, Focus::Keep);
    }
}

impl OutputHandler for State {}
impl TabletSeatHandler for State {
    type ToolFocus = WlSurface;
}

smithay::delegate_dispatch2!(State);
