//! Tells the shell of windows and workspaces and takes its commands, in the
//! words of niri. So the same shell runs under both, and `niri msg` works.
//!
//! What differs: minimised windows are something the desk knows itself. The
//! shell keeps them on a workspace with a certain name, so they are shown to
//! it there.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use niri_ipc::{
    Action, Cast, CastKind, CastTarget, Event, KeyboardLayouts, LogicalOutput, Mode, Output,
    PositionChange, Reply, Request, Response, Timestamp, Window, WindowLayout, Workspace,
    WorkspaceReferenceArg as To,
};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, LoopHandle, Mode as Readiness, PostAction};
use smithay::reexports::rustix::net::sockopt;
use smithay::reexports::wayland_server::Resource;

use crate::capture::Source;
use crate::desk::{Place, SPACES, Win};
use crate::previews;
use crate::screen::turn_told;
use crate::state::State;
use crate::windows::Known;

/// The name the shell gives the workspace of the minimised windows.
const HIDDEN: &str = "niwoe-minimized";
/// The name it gives the part of a workspace on another screen than the
/// main one, before the id of the one there.
const PART: &str = "niwoe-next-";
/// No screen gets so high a number.
const HIDDEN_ID: u64 = u32::MAX as u64;
/// From the workspaces of one screen to those of the next in the ids.
const STEP: u64 = 16;
/// Nothing the shell asks is longer.
const LONGEST: usize = 1 << 16;
/// More at once nobody needs.
const CONNECTIONS: usize = 64;
/// Characters of a title the shell is told: longer than any bar shows.
const TITLE: usize = 256;

pub struct Ipc {
    path: PathBuf,
    /// Who wants to hear of every change.
    followers: Vec<UnixStream>,
    /// What they heard last.
    told: [String; 4],
    /// Something happened that may have changed it.
    pub stale: bool,
    /// Held by every connection, to count them.
    count: Arc<()>,
}

impl Drop for Ipc {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Ipc {
    pub fn listen(name: &str, events: &LoopHandle<'static, State>) -> std::io::Result<Self> {
        let folder = std::env::var_os("XDG_RUNTIME_DIR").ok_or(std::io::ErrorKind::NotFound)?;
        let path = Path::new(&folder).join(format!("niwoe-compositor.{name}.sock"));
        // One of a compositor that crashed; the Wayland name is ours alone
        let _ = std::fs::remove_file(&path);
        let socket = std::os::unix::net::UnixListener::bind(&path)?;
        socket.set_nonblocking(true)?;
        let source = Generic::new(socket, Interest::READ, Readiness::Level);
        let added = events.insert_source(source, |_, socket, state| {
            while let Ok((stream, _)) = socket.accept() {
                state.take_in(stream);
            }
            Ok(PostAction::Continue)
        });
        added.map_err(|e| std::io::Error::other(e.error))?;
        Ok(Self {
            path,
            followers: Vec::new(),
            told: Default::default(),
            stale: true,
            count: Arc::new(()),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Whether the whole line went out. Nobody may hold up the desktop by not
/// reading: such a connection is given up, and the shell comes back.
fn say(stream: &mut UnixStream, line: &str) -> bool {
    let all = format!("{line}\n");
    stream.write_all(all.as_bytes()).is_ok()
}

fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn space_id(place: &Place, space: usize) -> u64 {
    place.number * STEP + space as u64 + 1
}

impl State {
    fn take_in(&mut self, stream: UnixStream) {
        if Arc::strong_count(&self.ipc.count) > CONNECTIONS || stream.set_nonblocking(true).is_err()
        {
            return;
        }
        // Room for the list of very many windows in one go
        let _ = sockopt::set_socket_send_buffer_size(&stream, 1 << 20);
        let (mut waiting, counted) = (Vec::new(), self.ipc.count.clone());
        let source = Generic::new(stream, Interest::READ, Readiness::Level);
        let added = self.events.insert_source(source, move |_, stream, state| {
            let _ = &counted;
            let mut part = [0u8; 4096];
            // SAFETY: the stream is neither closed nor replaced
            let stream = unsafe { stream.get_mut() };
            match stream.read(&mut part) {
                Ok(0) => return Ok(PostAction::Remove),
                Ok(n) => waiting.extend_from_slice(&part[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return Ok(PostAction::Remove),
            }
            while let Some(end) = waiting.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = waiting.drain(..=end).collect();
                if !state.answer(&line, stream) {
                    return Ok(PostAction::Remove);
                }
            }
            Ok(if waiting.len() > LONGEST {
                PostAction::Remove
            } else {
                PostAction::Continue
            })
        });
        if let Err(error) = added {
            tracing::warn!("a program could not ask: {error}");
        }
    }

    /// Answer one line. Whether the connection stays.
    fn answer(&mut self, line: &[u8], stream: &mut UnixStream) -> bool {
        self.ipc.stale = true;
        let request = match serde_json::from_slice::<Request>(line) {
            Ok(request) => request,
            Err(error) => {
                let ours = serde_json::from_slice(line);
                let done = match ours {
                    Ok(previews::Request::NiwoePreviews(wanted)) => self.show_previews(wanted),
                    Ok(previews::Request::NiwoeKeys) => {
                        let keys = serde_json::json!({ "Ok": crate::keys::listed() });
                        return say(stream, &keys.to_string());
                    }
                    Ok(previews::Request::NiwoeRest) => {
                        self.fall_quiet();
                        Ok(())
                    }
                    Ok(previews::Request::NiwoeWake) => {
                        self.rested_enough();
                        Ok(())
                    }
                    Err(_) => Err(error.to_string()),
                };
                return say(stream, &json(&done.map(|()| Response::Handled)));
            }
        };
        let reply = match request {
            Request::Version => Ok(Response::Version(env!("CARGO_PKG_VERSION").into())),
            Request::Outputs => {
                let there = (0..self.monitors.len()).filter(|at| !self.monitors[*at].absent);
                let all = there.map(|at| self.output_told(self.output(at), Some(at)));
                let off = self
                    .switched_off()
                    .iter()
                    .map(|o| self.output_told(o, None));
                let all = all.chain(off);
                let all: HashMap<_, _> = all.map(|o| (o.name.clone(), o)).collect();
                Ok(Response::Outputs(all))
            }
            Request::FocusedOutput => Ok(Response::FocusedOutput(Some({
                let at = self.desk.here();
                self.output_told(self.output(at), Some(at))
            }))),
            Request::Workspaces => Ok(Response::Workspaces(self.workspaces_told())),
            Request::Windows => Ok(Response::Windows(self.windows_told())),
            Request::FocusedWindow => {
                let mut all = self.windows_told().into_iter();
                Ok(Response::FocusedWindow(all.find(|w| w.is_focused)))
            }
            Request::KeyboardLayouts => Ok(Response::KeyboardLayouts(self.keyboard_told())),
            Request::Casts => Ok(Response::Casts(self.casts_told())),
            Request::EventStream => return self.add_follower(stream),
            Request::Output { output, action } => {
                let done = self.configure_screen(&output, action);
                done.map(Response::OutputConfigChanged)
            }
            Request::Action(action) => self.act(action).map(|()| Response::Handled),
            other => Err(format!("not known here: {other:?}")),
        };
        if let Err(error) = &reply {
            tracing::info!("refused: {error}");
        }
        say(stream, &json(&reply))
    }

    fn act(&mut self, action: Action) -> Result<(), String> {
        let gone = || "no such window or workspace".to_owned();
        match action {
            Action::FocusWindow { id } => {
                self.on_layer = None;
                self.desk.raise(id);
            }
            Action::CloseWindow { id } => {
                self.close(id.or(self.desk.focus()).ok_or_else(gone)?);
            }
            Action::MaximizeWindowToEdges { id } => {
                let id = id.or(self.desk.focus()).ok_or_else(gone)?;
                self.desk.toggle_fill(id);
            }
            Action::FullscreenWindow { id } => {
                let id = id.or(self.desk.focus()).ok_or_else(gone)?;
                self.desk.toggle_fullscreen(id);
            }
            Action::FocusWorkspace { reference, .. } => {
                let (place, space) = self.space_of(&reference).ok_or_else(gone)?;
                self.on_layer = None;
                self.desk.be_on(place);
                self.desk.go_to(space);
            }
            Action::MoveWindowToWorkspace {
                window_id,
                reference,
                focus,
            } => {
                let id = window_id.or(self.desk.focus()).ok_or_else(gone)?;
                if is_hidden(&reference) {
                    self.desk.minimize(id);
                } else {
                    let (place, space) = self.space_of(&reference).ok_or_else(gone)?;
                    self.desk.move_over(id, place);
                    self.desk.send(id, space);
                    if focus {
                        self.desk.raise(id);
                    }
                }
            }
            Action::SetWorkspaceName { name, workspace } => {
                let to = self.space_or_current(workspace.as_ref());
                let (_, space) = to.ok_or_else(gone)?;
                if name == HIDDEN {
                    self.desk.minimize_all_on(space);
                } else {
                    self.desk.set_name(space, Some(name));
                }
            }
            Action::UnsetWorkspaceName { reference } => {
                if !reference.as_ref().is_some_and(is_hidden) {
                    let to = self.space_or_current(reference.as_ref());
                    let (_, space) = to.ok_or_else(gone)?;
                    self.desk.set_name(space, None);
                }
            }
            Action::StopCast { session_id } => {
                self.stop_sharing(session_id)
                    .then_some(())
                    .ok_or_else(gone)?;
            }
            Action::FocusMonitor { output } => {
                let at = self.monitor_named(&output).ok_or_else(gone)?;
                self.desk.be_on(at);
            }
            Action::MoveFloatingWindow { id, x, y } => {
                let id = id.or(self.desk.focus()).ok_or_else(gone)?;
                let (PositionChange::AdjustFixed(x), PositionChange::AdjustFixed(y)) = (x, y)
                else {
                    return Err("a window only moves by so much".into());
                };
                self.desk.shift(id, x, y);
            }
            Action::PowerOffMonitors {} => self.sleep(),
            Action::PowerOnMonitors {} => self.wake(),
            Action::Quit { .. } => self.signal.stop(),
            other => return Err(format!("not known here: {other:?}")),
        }
        self.arrange();
        Ok(())
    }

    /// The screen and the workspace on it.
    fn space_of(&self, to: &To) -> Option<(usize, usize)> {
        let places = self.desk.places();
        let (place, space) = match to {
            To::Id(id) => {
                let place = places.iter().position(|p| p.number == id / STEP)?;
                (place, usize::try_from(id % STEP).ok()?.checked_sub(1)?)
            }
            To::Index(index) => (self.desk.here(), usize::from(*index).checked_sub(1)?),
            To::Name(name) => {
                let space = (0..SPACES).find(|s| self.desk.name(*s) == Some(name))?;
                (self.desk.here(), space)
            }
        };
        (space < SPACES).then_some((place, space))
    }

    fn space_or_current(&self, to: Option<&To>) -> Option<(usize, usize)> {
        let current = (self.desk.here(), self.desk.current());
        to.map_or(Some(current), |to| self.space_of(to))
    }

    // ---- What there is -------------------------------------------------------

    fn output_told(&self, output: &smithay::output::Output, at: Option<usize>) -> Output {
        let about = output.physical_properties();
        let (mode, preferred) = (output.current_mode(), output.preferred_mode());
        let modes = output.modes();
        let logical = at.map(|at| self.desk.places()[at].screen);
        Output {
            name: output.name(),
            make: about.make,
            model: about.model,
            serial: None,
            physical_size: Some((about.size.w as u32, about.size.h as u32)).filter(|s| s.0 > 0),
            current_mode: mode.and_then(|mode| modes.iter().position(|m| *m == mode)),
            modes: modes
                .iter()
                .map(|m| Mode {
                    width: m.size.w as u16,
                    height: m.size.h as u16,
                    refresh_rate: m.refresh as u32,
                    is_preferred: Some(*m) == preferred,
                })
                .collect(),
            is_custom_mode: false,
            vrr_supported: false,
            vrr_enabled: false,
            max_bpc: None,
            logical: logical.map(|screen| LogicalOutput {
                x: screen.x as i32,
                y: screen.y as i32,
                width: screen.w as u32,
                height: screen.h as u32,
                scale: output.current_scale().fractional_scale(),
                transform: turn_told(output.current_transform()),
            }),
        }
    }

    fn workspaces_told(&self) -> Vec<Workspace> {
        let desk = &self.desk;
        let one = |id, idx, name, place: &Place| Workspace {
            id,
            idx,
            name,
            output: Some(place.name.clone()),
            is_urgent: false,
            is_active: false,
            is_focused: false,
            active_window_id: None,
        };
        let main = self.main_screen();
        let mut order: Vec<_> = desk.places().iter().enumerate().collect();
        order.sort_by_key(|(at, _)| *at != main);
        let mut all = Vec::new();
        for (at, place) in order {
            for space in 0..desk.used() {
                let seen = space == desk.current();
                let on_it = |w: &&Win| w.place() == at && w.space() == space && !w.minimized;
                let name = if at == main {
                    desk.name(space).cloned()
                } else {
                    let whole = space_id(&desk.places()[main], space);
                    Some(format!("{PART}{whole}"))
                };
                all.push(Workspace {
                    is_active: seen,
                    is_focused: seen && at == desk.here(),
                    active_window_id: desk.windows().iter().rfind(on_it).map(|w| w.id),
                    ..one(space_id(place, space), space as u8 + 1, name, place)
                });
            }
        }
        if desk.minimized().next().is_some() {
            let (name, main) = (Some(HIDDEN.into()), &desk.places()[main]);
            all.push(one(HIDDEN_ID, desk.used() as u8 + 1, name, main));
        }
        all
    }

    fn windows_told(&self) -> Vec<Window> {
        // While the shell has the keys no window has them
        let focus = self.desk.focus().filter(|_| self.layer_focus().is_none());
        let mut all: Vec<_> = self.desk.windows().iter().enumerate().collect();
        all.sort_by_key(|(_, w)| w.id);
        all.into_iter()
            .filter_map(|(height, win)| {
                let known = self.windows.get(&win.id)?;
                let place = &self.desk.places()[win.place()];
                let rect = self.desk.rect(win);
                let corner = (rect.x - place.screen.x, rect.y - place.screen.y);
                let (title, app_id) = known.names();
                Some(Window {
                    id: win.id,
                    title: title.map(short),
                    app_id: app_id.map(short),
                    pid: self.pid(known),
                    workspace_id: Some(if win.minimized {
                        HIDDEN_ID
                    } else {
                        space_id(place, win.space())
                    }),
                    is_focused: focus == Some(win.id),
                    is_floating: true,
                    is_urgent: known.waiting,
                    layout: WindowLayout {
                        pos_in_scrolling_layout: None,
                        tile_size: (rect.w, rect.h),
                        window_size: (rect.w as i32, rect.h as i32),
                        tile_pos_in_workspace_view: Some(corner),
                        window_offset_in_tile: (0.0, 0.0),
                    },
                    // Not a time, but the order they lie in
                    focus_timestamp: Some(Timestamp {
                        secs: height as u64 + 1,
                        nanos: 0,
                    }),
                })
            })
            .collect()
    }

    /// What others get to see.
    fn casts_told(&self) -> Vec<Cast> {
        let casts = self.shared().map(|shared| Cast {
            stream_id: shared.number,
            session_id: shared.number,
            kind: if shared.direct {
                CastKind::WlrScreencopy
            } else {
                CastKind::PipeWire
            },
            target: match shared.source {
                Source::Screen(number) => {
                    let mut places = self.desk.places().iter();
                    let place = places.find(|p| p.number == number);
                    let name = place.map(|p| p.name.clone()).unwrap_or_default();
                    CastTarget::Output { name }
                }
                Source::Window(id) => CastTarget::Window { id },
            },
            is_dynamic_target: false,
            is_active: true,
            pid: None,
            pw_node_id: None,
        });
        casts.collect()
    }

    fn keyboard_told(&self) -> KeyboardLayouts {
        KeyboardLayouts {
            names: vec![self.look.keyboard.layout.clone()],
            current_idx: 0,
        }
    }

    fn pid(&self, known: &Known) -> Option<i32> {
        let client = known.toplevel().wl_surface().client()?;
        client.get_credentials(&self.display).ok().map(|c| c.pid)
    }

    // ---- Telling it ----------------------------------------------------------

    fn add_follower(&mut self, stream: &mut UnixStream) -> bool {
        let Ok(mut follower) = stream.try_clone() else {
            return false;
        };
        let all = [
            json(&Reply::Ok(Response::Handled)),
            json(&self.workspaces_event()),
            json(&self.windows_event()),
            json(&self.casts_event()),
            json(&self.keyboard_event()),
        ];
        let heard = say(&mut follower, &all.join("\n"));
        if heard {
            self.ipc.followers.push(follower);
        }
        heard
    }

    fn workspaces_event(&self) -> Event {
        Event::WorkspacesChanged {
            workspaces: self.workspaces_told(),
        }
    }

    fn windows_event(&self) -> Event {
        Event::WindowsChanged {
            windows: self.windows_told(),
        }
    }

    fn keyboard_event(&self) -> Event {
        Event::KeyboardLayoutsChanged {
            keyboard_layouts: self.keyboard_told(),
        }
    }

    fn casts_event(&self) -> Event {
        Event::CastsChanged {
            casts: self.casts_told(),
        }
    }

    /// Tell the shell what changed. Costs nothing while nobody listens.
    pub fn tell(&mut self) {
        // Moving a window would send every step of it
        if self.ipc.followers.is_empty() || self.held.is_some() || !self.ipc.stale {
            return;
        }
        self.ipc.stale = false;
        let now = [
            json(&self.workspaces_event()),
            json(&self.windows_event()),
            json(&self.casts_event()),
            json(&self.keyboard_event()),
        ];
        let news = now.iter().zip(&self.ipc.told).filter(|(a, b)| a != b);
        let news: Vec<_> = news.map(|(line, _)| line.clone()).collect();
        for line in news {
            self.ipc.followers.retain_mut(|f| say(f, &line));
        }
        self.ipc.told = now;
    }
}

/// Titles are of strangers: long ones are cut, and nothing in them may
/// turn a text around or hide in it.
fn short(text: String) -> String {
    let text = text.replace(niwoe_sys::words::hidden, " ");
    match text.char_indices().nth(TITLE) {
        Some((end, _)) => text[..end].to_owned(),
        None => text,
    }
}

fn is_hidden(to: &To) -> bool {
    matches!(to, To::Id(HIDDEN_ID)) || matches!(to, To::Name(name) if name == HIDDEN)
}
