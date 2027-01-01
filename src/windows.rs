//! Brings the windows of the programs to where the desk wants them.

use smithay::backend::renderer::element::Id as ElementId;
use smithay::desktop::{PopupManager, Window, layer_map_for_output};
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as Xdg;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{IsAlive, Logical, Rectangle, SERIAL_COUNTER, Size};
use smithay::wayland::compositor::with_states;
use smithay::wayland::foreign_toplevel_list::ForeignToplevelHandle;
use smithay::wayland::shell::xdg::{SurfaceCachedState, ToplevelSurface, XdgToplevelSurfaceData};

use crate::desk::{Edges, Id, Mode, Rect};
use crate::monitors::tell_scale;
use crate::state::{Held, State};

pub struct Known {
    pub window: Window,
    /// The program has shown something and has a place on the desk.
    pub placed: bool,
    /// How it asked to be shown before it had a place.
    pub wish: Mode,
    /// The edges pulled last. The opposite ones stay where they are while
    /// the program is still drawing its new size.
    pub pulled: Edges,
    /// It lets the compositor decorate it. All others draw buttons of
    /// their own.
    pub bare: bool,
    /// Asks to draw its frame, and then draws none.
    pub frameless: bool,
    /// One of our programs, whose heads have the buttons.
    pub ours: bool,
    /// Its entry in the list others choose a window from.
    pub listed: Option<ForeignToplevelHandle>,
    /// The screen whose scale it was told.
    pub told: Option<usize>,
    /// It came while the user was busy elsewhere, and was not looked at yet.
    pub waiting: bool,
    /// Somebody the user works with sent for it before it had a place.
    pub invited: bool,
    /// The lines round it, known again in the next picture.
    pub lines: [ElementId; 4],
    pub shadow: ElementId,
    /// Its size, where it begins, and its smallest size, as drawn last.
    drawn: Option<(Rectangle<i32, Logical>, Size<i32, Logical>)>,
}

impl Known {
    /// Whether it needs our buttons.
    pub fn wants_buttons(&self) -> bool {
        self.frameless || (self.bare && !self.ours)
    }

    pub fn toplevel(&self) -> &ToplevelSurface {
        // Only Wayland windows are ever added
        self.window.toplevel().expect("a Wayland window")
    }
}

impl Known {
    /// Its title and the name of its program.
    pub fn names(&self) -> (Option<String>, Option<String>) {
        with_states(self.toplevel().wl_surface(), |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>();
            let data = data.and_then(|d| d.lock().ok());
            data.map_or((None, None), |d| (d.title.clone(), d.app_id.clone()))
        })
    }
}

impl State {
    pub fn id_of(&self, surface: &WlSurface) -> Option<Id> {
        let mut all = self.windows.iter();
        all.find(|(_, k)| k.toplevel().wl_surface() == surface)
            .map(|(id, _)| *id)
    }

    pub fn add(&mut self, surface: ToplevelSurface) {
        self.last_id += 1;
        let known = Known {
            window: Window::new_wayland_window(surface),
            placed: false,
            wish: Mode::Free,
            pulled: Edges::default(),
            bare: false,
            frameless: false,
            ours: false,
            listed: None,
            told: None,
            waiting: false,
            invited: false,
            lines: std::array::from_fn(|_| ElementId::new()),
            shadow: ElementId::new(),
            drawn: None,
        };
        self.windows.insert(self.last_id, known);
    }

    pub fn remove(&mut self, id: Id) {
        if let Some(known) = self.windows.remove(&id) {
            self.take_away(id, &known);
        }
        self.arrange();
    }

    /// It is no longer on the desk, nor in any list.
    fn take_away(&mut self, id: Id, known: &Known) {
        self.space.unmap_elem(&known.window);
        if let Some(listed) = &known.listed {
            self.capture.list.remove_toplevel(listed);
        }
        let holds = match &self.held {
            Some(Held::Window(held)) => held.id == id,
            Some(Held::Edge(held)) => held.id == id,
            None => false,
        };
        if holds {
            self.held = None;
        }
        self.desk.close(id);
    }

    /// The program hides its window, but keeps it for later. It starts over
    /// then, and only then is told a size.
    fn hide(&mut self, id: Id) {
        if let Some(mut known) = self.windows.remove(&id) {
            self.take_away(id, &known);
            (known.placed, known.listed, known.told) = (false, None, None);
            known.drawn = None;
            self.windows.insert(id, known);
        }
        self.arrange();
    }

    /// The program drew something new.
    pub fn committed(&mut self, id: Id) {
        let Some(known) = self.windows.get(&id) else {
            return;
        };
        let top = known.toplevel().clone();
        known.window.on_commit();
        let configured = with_states(top.wl_surface(), |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>();
            data.and_then(|d| d.lock().ok().map(|d| d.initial_configure_sent))
        });
        if configured == Some(false) && known.placed {
            return self.hide(id);
        }
        if configured == Some(false) {
            // It chooses its own size, but not more than there is room for
            let screen = self.desk.places()[self.desk.here()].screen;
            top.with_pending_state(|state| {
                state.bounds = Some(Size::from((screen.w as i32, screen.h as i32)));
            });
            top.send_configure();
            return;
        }
        let geometry = known.window.geometry();
        let size = geometry.size;
        if size.w <= 0 || size.h <= 0 {
            return;
        }
        let taken = (f64::from(size.w), f64::from(size.h));
        let least = with_states(top.wl_surface(), |states| {
            let mut cached = states.cached_state.get::<SurfaceCachedState>();
            cached.current().min_size
        });
        let drawn = Some((geometry, least));
        let mut news = known.drawn != drawn;
        if !known.placed {
            let parent = top.parent().and_then(|p| self.id_of(&p));
            let busy = self
                .desk
                .focus()
                .filter(|_| !known.invited && !self.may_take_keys(id));
            self.desk.open(id, taken, parent);
            let waiting = busy.is_some_and(|busy| self.desk.step_back(id, busy));
            let app = with_states(top.wl_surface(), |states| {
                let data = states.data_map.get::<XdgToplevelSurfaceData>()?;
                data.lock().ok()?.app_id.clone()
            });
            if let Some(known) = self.windows.get_mut(&id) {
                known.placed = true;
                (known.waiting, known.invited) = (waiting, false);
                let wish = std::mem::replace(&mut known.wish, Mode::Free);
                self.desk.set_mode(id, wish);
                known.ours = app.as_ref().is_some_and(|a| a.starts_with("org.niwoe."));
                known.frameless = app.as_deref() == Some("kitty");
            }
            self.list_window(id);
        } else if self.held.is_none() {
            // Only an answer to the size it has now counts, not a late
            // picture in an old one
            let answered = top.with_committed_state(|state| state.and_then(|s| s.size));
            let asked = top.with_pending_state(|state| state.size);
            if answered == asked && asked.is_some_and(|a| a != size) {
                self.desk.took(id, taken);
                news = true;
            }
        }
        // Most pictures change nothing about where it is
        if news {
            if let Some(known) = self.windows.get_mut(&id) {
                known.drawn = drawn;
            }
            self.desk.set_least(id, (least.w.into(), least.h.into()));
            self.arrange();
        }
    }

    /// A new picture of a window: only the screens that show it need one.
    pub fn drawn(&mut self, id: Id) {
        if self.previews.touch(id) {
            self.dirty = true;
        }
        if self.asleep || self.lock.hides() || !self.desk.shown().any(|w| w.id == id) {
            return self.beat_unseen();
        }
        let window = self.windows.get(&id).map(|k| k.window.clone());
        let place = window.and_then(|w| self.space.element_bbox(&w));
        let Some(place) = place else { return };
        let place = place.to_f64();
        let place = Rect::new(place.loc.x, place.loc.y, place.size.w, place.size.h);
        for at in 0..self.monitors.len() {
            if self.view(at).sees(&place) {
                self.monitors[at].redraw = true;
            }
        }
    }

    /// Others may choose it now, under a name that says its number.
    fn list_window(&mut self, id: Id) {
        let name = format!("{}-{id}", std::process::id());
        let list = &mut self.capture.list;
        let listed = list.new_toplevel_with_identifier::<Self>("", "", name);
        if let Some(known) = self.windows.get_mut(&id) {
            known.listed = Some(listed);
        }
        self.name_window(id);
    }

    /// It says what it is called, or calls itself something else.
    pub fn name_window(&self, id: Id) {
        let Some(known) = self.windows.get(&id) else {
            return;
        };
        if let Some(listed) = &known.listed {
            let (title, app) = known.names();
            listed.send_title(&title.unwrap_or_default());
            listed.send_app_id(&app.unwrap_or_default());
            listed.send_done();
        }
    }

    /// Give every window the place, size and state it has on the desk.
    pub fn arrange(&mut self) {
        self.dirty = true;
        self.ipc.stale = true;
        let focus = self.desk.focus();
        let held = matches!(self.held, Some(Held::Edge(_)));
        let shown: Vec<_> = self
            .desk
            .shown()
            .map(|w| (w.id, w.mode, w.place(), self.desk.rect(w)))
            .collect();
        if let Some(known) = focus.and_then(|id| self.windows.get_mut(&id)) {
            known.waiting = false;
        }
        for (id, known) in &self.windows {
            if !shown.iter().any(|(s, ..)| s == id) {
                self.space.unmap_elem(&known.window);
            }
        }
        if self.windows.len() > shown.len() {
            self.beat_unseen();
        }
        for (id, mode, place, rect) in shown {
            let Some(known) = self.windows.get_mut(&id) else {
                continue;
            };
            if known.told.replace(place) != Some(place) {
                let output = &self.monitors[place].output;
                tell_scale(known.toplevel().wl_surface(), output);
            }
            let size = Size::from((rect.w.max(1.0) as i32, rect.h.max(1.0) as i32));
            let top = known.toplevel();
            top.with_pending_state(|state| {
                state.size = Some(size);
                let mut set = |what, on| {
                    if on {
                        state.states.set(what);
                    } else {
                        state.states.unset(what);
                    }
                };
                set(Xdg::Activated, focus == Some(id));
                set(Xdg::Maximized, mode == Mode::Filled);
                set(Xdg::Fullscreen, mode == Mode::Fullscreen);
                set(Xdg::Resizing, held && focus == Some(id));
                // Keeps programs from drawing shadows of their own and from
                // rounding their size
                for side in [
                    Xdg::TiledLeft,
                    Xdg::TiledRight,
                    Xdg::TiledTop,
                    Xdg::TiledBottom,
                ] {
                    set(side, true);
                }
            });
            top.send_pending_configure();
            // While it still draws the old size the far edge stays put
            let now = known.window.geometry().size.to_f64();
            let x = if known.pulled.left {
                rect.right() - now.w
            } else {
                rect.x
            };
            let y = if known.pulled.top {
                rect.bottom() - now.h
            } else {
                rect.y
            };
            let at = (x.round() as i32, y.round() as i32);
            self.space.map_element(known.window.clone(), at, false);
        }
        self.focus_keyboard();
    }

    /// The keys go to the active window, unless the shell wants them. While
    /// the session is locked only the lock screen gets them.
    pub fn focus_keyboard(&mut self) {
        let window = self.desk.focus().and_then(|id| self.windows.get(&id));
        let surface = window.map(|k| k.toplevel().wl_surface().clone());
        let surface = if self.lock.is_closed() {
            self.lock.focus(self.output(self.desk.here())).cloned()
        } else {
            self.layer_focus().or(surface)
        };
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if keyboard.current_focus() != surface {
            keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
        }
    }

    /// Close every open menu.
    pub fn dismiss_popups(&mut self) {
        let windows = self.windows.values();
        let mut roots: Vec<_> = windows.map(|k| k.toplevel().wl_surface().clone()).collect();
        for monitor in &self.monitors {
            let layers = layer_map_for_output(&monitor.output);
            roots.extend(layers.layers().map(|l| l.wl_surface().clone()));
        }
        for root in roots.iter().filter(|r| r.alive()) {
            for (popup, _) in PopupManager::popups_for_surface(root) {
                let _ = PopupManager::dismiss_popup(root, &popup);
            }
        }
    }
}
