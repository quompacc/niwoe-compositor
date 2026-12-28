//! Mouse and keyboard. Both can do everything.

use niwoe_scene::window::Button as Own;
use smithay::backend::input::{
    AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
    InputTime, KeyState, KeyboardKeyEvent, Keycode, PointerAxisEvent, PointerButtonEvent,
};
use smithay::desktop::WindowSurfaceType;
use smithay::input::keyboard::{FilterResult, Keysym, ModifiersState, keysyms};
use smithay::input::pointer::{AxisFrame, ButtonEvent, CursorIcon, CursorImageStatus, MotionEvent};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Serial};

use crate::desk::{Edges, Id, Mode, SPACES};
use crate::hud::{Button, Target};
use crate::state::{Held, Screen, State};

pub const LEFT: u32 = 0x110;
pub const RIGHT: u32 = 0x111;

/// The step of the keys for width, as part of the desk.
const STEP: f64 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Close,
    Fill,
    Fullscreen,
    Minimize,
    Push(i32, i32),
    Widen(bool),
    Next,
    Arrange,
    GoTo(usize),
    Send(usize),
    Terminal,
    Lock,
    Quit,
}

/// The command of a key pressed together with the modifier.
fn command(key: Keysym, shift: bool) -> Option<Command> {
    use keysyms as k;
    Some(match key.raw() {
        k::KEY_q => Command::Close,
        k::KEY_f if shift => Command::Fullscreen,
        k::KEY_f => Command::Fill,
        k::KEY_m => Command::Minimize,
        k::KEY_Left => Command::Push(-1, 0),
        k::KEY_Right => Command::Push(1, 0),
        k::KEY_Up => Command::Push(0, -1),
        k::KEY_Down => Command::Push(0, 1),
        k::KEY_plus => Command::Widen(true),
        k::KEY_minus => Command::Widen(false),
        k::KEY_Tab => Command::Next,
        k::KEY_t => Command::Arrange,
        k::KEY_Return => Command::Terminal,
        k::KEY_l => Command::Lock,
        k::KEY_e if shift => Command::Quit,
        n @ k::KEY_1..=k::KEY_9 if shift => Command::Send((n - k::KEY_1) as usize),
        n @ k::KEY_1..=k::KEY_9 => Command::GoTo((n - k::KEY_1) as usize),
        _ => return None,
    })
}

impl State {
    /// In a window on another desktop the Super key belongs to that one.
    fn is_command(&self, keys: &ModifiersState) -> bool {
        match self.screen {
            Screen::Nested(_) => keys.alt,
            Screen::Hidden(_) => keys.logo,
        }
    }

    pub fn input<I: InputBackend>(&mut self, event: InputEvent<I>) {
        self.protocols.idle.notify_activity(&self.seat);
        match event {
            InputEvent::Keyboard { event } => {
                self.key(event.key_code(), event.state(), event.time());
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let screen = self.desk.screen();
                let size = (screen.w as i32, screen.h as i32).into();
                self.pointer_to(event.position_transformed(size), event.time());
            }
            InputEvent::PointerButton { event } => {
                self.button(event.button_code(), event.state(), event.time());
            }
            InputEvent::PointerAxis { event } => self.scroll::<I>(&event),
            _ => {}
        }
    }

    // ---- Keyboard ------------------------------------------------------------

    pub fn key(&mut self, code: Keycode, pressed: KeyState, time: InputTime) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let found = keyboard.input(self, code, pressed, serial, time, |state, keys, sym| {
            let ours = !state.lock.is_closed() && state.is_command(keys);
            if pressed != KeyState::Pressed || !ours {
                return FilterResult::Forward;
            }
            // The key itself: with Shift the 1 would be an exclamation mark
            let raw = sym.raw_latin_sym_or_raw_current_sym();
            match raw.and_then(|key| command(key, keys.shift)) {
                Some(command) => FilterResult::Intercept(command),
                None => FilterResult::Forward,
            }
        });
        if let Some(command) = found {
            self.run(command);
        }
    }

    fn run(&mut self, command: Command) {
        self.on_layer = None;
        let desk = &mut self.desk;
        match (command, desk.focus()) {
            (Command::GoTo(space), _) if space < SPACES => desk.go_to(space),
            (Command::Next, _) => desk.next(),
            (Command::Arrange, _) => desk.toggle_arranged(),
            (Command::Terminal, _) => self.spawn("kitty"),
            (Command::Lock, _) => self.spawn("niwoe-lock"),
            (Command::Quit, _) => self.signal.stop(),
            (Command::Close, Some(id)) => self.close(id),
            (Command::Fill, Some(id)) => desk.toggle_fill(id),
            (Command::Fullscreen, Some(id)) => desk.toggle_fullscreen(id),
            (Command::Minimize, Some(id)) => desk.minimize(id),
            (Command::Push(dx, dy), Some(id)) => desk.push(id, dx, dy),
            (Command::Widen(more), Some(id)) => desk.widen(id, if more { STEP } else { -STEP }),
            (Command::Send(space), Some(id)) => desk.send(id, space),
            _ => {}
        }
        self.arrange();
    }

    /// Ask a program to close its window. It may first ask the user.
    pub fn close(&mut self, id: Id) {
        if let Some(known) = self.windows.get(&id) {
            known.toplevel().send_close();
        }
    }

    // ---- Pointer -------------------------------------------------------------

    pub fn pointer_to(&mut self, at: Point<f64, Logical>, time: InputTime) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        match &mut self.held {
            Some(Held::Window(held)) => {
                self.desk.move_to(held, at.x, at.y);
                self.arrange();
            }
            Some(Held::Edge(held)) => {
                self.desk.resize_to(held, at.x, at.y);
                self.arrange();
            }
            None => {}
        }
        // Buttons and edges belong to the compositor, not to the program
        let target = self.target(at);
        let focus = match target {
            _ if self.lock.is_closed() => self.lock_at(at),
            _ if self.held.is_some() => None,
            Some(Target::Window(_)) => self.surface_at(at),
            Some(_) => self.popup_at(at),
            None => self.popup_at(at).or_else(|| self.layer_at(at)),
        };
        if focus.is_none() && !pointer.is_grabbed() {
            self.cursor = CursorImageStatus::Named(self.own_cursor(target));
            self.show_cursor();
        }
        let event = MotionEvent {
            location: at,
            serial: SERIAL_COUNTER.next_serial(),
            time,
        };
        pointer.motion(self, focus, &event);
        pointer.frame(self);
        self.dirty = true;
    }

    fn target(&mut self, at: Point<f64, Logical>) -> Option<Target> {
        let closed = self.lock.is_closed() || self.held.is_some();
        if closed || self.front_layer_at(at).is_some() {
            self.hud.leave();
            return None;
        }
        let windows = &self.windows;
        let bare = |id| windows.get(&id).is_some_and(|k| k.bare && !k.ours);
        self.hud.follow(&self.desk, at.x, at.y, bare)
    }

    /// The surface of the topmost window under a point, menus first.
    fn surface_at(&self, at: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        self.popup_at(at).or_else(|| {
            let (window, place) = self.space.element_under(at)?;
            let (surface, offset) =
                window.surface_under(at - place.to_f64(), WindowSurfaceType::ALL)?;
            Some((surface, (offset + place).to_f64()))
        })
    }

    /// Menus reach beyond their window.
    fn popup_at(&self, at: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        self.space.elements().rev().find_map(|window| {
            let place = self.space.element_location(window)? - window.geometry().loc;
            let (surface, offset) =
                window.surface_under(at - place.to_f64(), WindowSurfaceType::POPUP)?;
            Some((surface, (offset + place).to_f64()))
        })
    }

    pub fn button(&mut self, button: u32, state: ButtonState, time: InputTime) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let at = pointer.current_location();
        if self.lock.is_closed() {
            // Only the lock screen can be under the pointer
        } else if state == ButtonState::Released && self.held.is_some() {
            self.let_go(at);
        } else if state == ButtonState::Released && self.hud.pressed.is_some() {
            self.button_released(at);
        } else if state == ButtonState::Pressed && !pointer.is_grabbed() {
            let menu = self.popup_at(at).is_some() || self.layer_menu_at(at);
            if !menu {
                self.dismiss_popups();
                if self.pressed(button, at) {
                    return;
                }
            }
        }
        let event = ButtonEvent {
            serial,
            time,
            button,
            state,
        };
        pointer.button(self, &event);
        pointer.frame(self);
    }

    /// Whether the press was for the compositor.
    fn pressed(&mut self, button: u32, at: Point<f64, Logical>) -> bool {
        let target = self.target(at);
        let Some(id) = target.map(|t| match t {
            Target::Button(id, _) | Target::Edge(id, _) => id,
            Target::Bar(id) | Target::Chip(id) | Target::Window(id) => id,
        }) else {
            // The bar, the wallpaper, or nothing at all
            self.layer_pressed(at);
            return false;
        };
        self.on_layer = None;
        self.desk.raise(id);
        let serial = SERIAL_COUNTER.next_serial();
        let keys = self.seat.get_keyboard().map(|k| k.modifier_state());
        let command = keys.is_some_and(|k| self.is_command(&k));
        let mut ours = true;
        match target {
            Some(Target::Button(..) | Target::Bar(_)) if button != LEFT => {}
            Some(Target::Button(_, Button::Grip) | Target::Bar(_)) => self.hold_window(id, serial),
            Some(Target::Button(_, button)) => self.hud.pressed = Some((id, button)),
            Some(Target::Edge(_, edges)) if button == LEFT => self.hold_edge(id, edges, serial),
            // From anywhere in the window, with the key held
            Some(Target::Window(_)) if command && button == LEFT => self.hold_window(id, serial),
            Some(Target::Window(_)) if command && button == RIGHT => {
                let win = self.desk.get(id).map(|w| self.desk.rect(w));
                if let Some(rect) = win {
                    let edges = Edges::nearest(&rect, at.x, at.y);
                    self.hold_edge(id, edges, serial);
                }
            }
            Some(Target::Window(_)) => ours = false,
            _ => {}
        }
        self.arrange();
        ours
    }

    /// A button of ours acts when it is released where it was pressed.
    fn button_released(&mut self, at: Point<f64, Logical>) {
        let target = self.target(at);
        let Some((id, button)) = self.hud.pressed.take() else {
            return;
        };
        if target == Some(Target::Button(id, button)) {
            match button {
                Button::Own(Own::Minimize) => self.desk.minimize(id),
                Button::Own(Own::Fill) => self.desk.toggle_fill(id),
                Button::Own(Own::Close) => self.close(id),
                Button::Grip => {}
            }
        }
        // Other things may lie under the pointer now
        self.target(at);
        self.arrange();
    }

    /// The window follows the pointer until the button is released.
    pub fn hold_window(&mut self, id: Id, serial: Serial) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let at = pointer.current_location();
        if self.lock.is_closed() {
            return;
        }
        if let Some(held) = self.desk.begin_move(id, at.x, at.y) {
            pointer.unset_grab(self, serial, InputTime::now());
            self.held = Some(Held::Window(held));
            self.forget_pulled(id, Edges::default());
            self.own_shape(CursorIcon::Grabbing);
        }
    }

    pub fn hold_edge(&mut self, id: Id, edges: Edges, serial: Serial) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let full = |mode| matches!(mode, Mode::Filled | Mode::Fullscreen);
        if self.lock.is_closed() || self.desk.get(id).is_none_or(|w| full(w.mode)) {
            return;
        }
        let at = pointer.current_location();
        if let Some(held) = self.desk.begin_resize(id, edges, at.x, at.y) {
            pointer.unset_grab(self, serial, InputTime::now());
            self.held = Some(Held::Edge(held));
            self.forget_pulled(id, edges);
            self.own_shape(shape(edges));
        }
    }

    fn forget_pulled(&mut self, id: Id, edges: Edges) {
        if let Some(known) = self.windows.get_mut(&id) {
            known.pulled = edges;
        }
    }

    fn let_go(&mut self, at: Point<f64, Logical>) {
        if let Some(Held::Window(held)) = self.held.take() {
            self.desk.drop(&held, at.x, at.y);
        }
        self.own_shape(CursorIcon::Default);
        self.arrange();
    }

    fn scroll<I: InputBackend>(&mut self, event: &I::PointerAxisEvent) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let source = event.source();
        let mut frame = AxisFrame::new(event.time()).source(source);
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let steps = event.amount_v120(axis);
            let by = event.amount(axis);
            let by = by.unwrap_or_else(|| steps.unwrap_or(0.0) * 15.0 / 120.0);
            if by != 0.0 {
                frame = frame.value(axis, by);
                if let Some(steps) = steps {
                    frame = frame.v120(axis, steps as i32);
                }
            } else if source == AxisSource::Finger {
                frame = frame.stop(axis);
            }
        }
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    // ---- The pointer's shape -------------------------------------------------

    fn own_cursor(&self, target: Option<Target>) -> CursorIcon {
        match (&self.held, target) {
            (Some(Held::Window(_)), _) => CursorIcon::Grabbing,
            (Some(Held::Edge(held)), _) => shape(held.edges),
            (None, Some(Target::Edge(_, edges))) => shape(edges),
            (None, Some(Target::Button(_, Button::Grip) | Target::Bar(_))) => CursorIcon::Grab,
            _ => CursorIcon::Default,
        }
    }

    fn own_shape(&mut self, icon: CursorIcon) {
        self.cursor = CursorImageStatus::Named(icon);
        self.show_cursor();
    }

    /// On another desktop that one draws the pointer.
    pub fn show_cursor(&self) {
        if let Screen::Nested(backend) = &self.screen {
            let window = backend.window();
            match &self.cursor {
                CursorImageStatus::Named(icon) => {
                    window.set_cursor((*icon).into());
                    window.set_cursor_visible(true);
                }
                // Hidden, or drawn by the program itself
                _ => window.set_cursor_visible(false),
            }
        }
    }
}

fn shape(edges: Edges) -> CursorIcon {
    match (edges.left, edges.right, edges.top, edges.bottom) {
        (true, _, true, _) | (_, true, _, true) => CursorIcon::NwseResize,
        (true, _, _, true) | (_, true, true, _) => CursorIcon::NeswResize,
        (true, ..) | (_, true, ..) => CursorIcon::EwResize,
        _ => CursorIcon::NsResize,
    }
}
