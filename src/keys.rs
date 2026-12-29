//! What the keys do that belong to the desktop.

use std::time::Duration;

use smithay::input::keyboard::{KeysymHandle, ModifiersState, keysyms as k};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::state::State;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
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
    Quit,
    /// Another console of the computer.
    Console(i32),
    /// Start a program, most often to ask the shell for something.
    Start(&'static str),
    /// The same for the keys of sound, brightness and music.
    Media(&'static str),
}

impl Command {
    /// It harms nobody, and is wanted at the lock screen too.
    pub fn when_locked(self) -> bool {
        matches!(self, Self::Console(_) | Self::Media(_))
    }

    /// Again and again, as long as the key is held.
    pub fn repeats(self) -> bool {
        match self {
            Self::Widen(_) => true,
            Self::Media(line) => ["+", " -5", "%-"].iter().any(|step| line.contains(step)),
            _ => false,
        }
    }
}

/// The command of a key. `ours` is whether the command key is held.
pub fn command(sym: &KeysymHandle<'_>, keys: &ModifiersState, ours: bool) -> Option<Command> {
    let raw = sym.modified_sym().raw();
    // The key itself: with Shift the 1 would be an exclamation mark
    let plain = sym.raw_latin_sym_or_raw_current_sym()?.raw();
    of_the_computer(raw)
        .or_else(|| ours.then(|| with_command(plain, keys)).flatten())
        .or_else(|| alone(plain, keys))
}

fn of_the_computer(key: u32) -> Option<Command> {
    Some(match key {
        k::KEY_XF86Switch_VT_1..=k::KEY_XF86Switch_VT_12 => {
            Command::Console((key - k::KEY_XF86Switch_VT_1 + 1) as i32)
        }
        k::KEY_XF86AudioRaiseVolume => Command::Media("niwoe-ctl volume +5"),
        k::KEY_XF86AudioLowerVolume => Command::Media("niwoe-ctl volume -5"),
        k::KEY_XF86AudioMute => Command::Media("niwoe-ctl volume mute"),
        k::KEY_XF86AudioMicMute => Command::Media("wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle"),
        k::KEY_XF86MonBrightnessUp => Command::Media("brightnessctl --class=backlight set +10%"),
        k::KEY_XF86MonBrightnessDown => Command::Media("brightnessctl --class=backlight set 10%-"),
        k::KEY_XF86AudioPlay => Command::Media("playerctl play-pause"),
        k::KEY_XF86AudioStop => Command::Media("playerctl stop"),
        k::KEY_XF86AudioPrev => Command::Media("playerctl previous"),
        k::KEY_XF86AudioNext => Command::Media("playerctl next"),
        _ => return None,
    })
}

/// A key of the desktop, and how the shell lists it.
struct Key {
    sym: u32,
    /// Its name with the keys to be held, as niri writes them.
    name: &'static str,
    command: Command,
    /// In English; the shell translates it.
    title: &'static str,
    group: &'static str,
}

const fn key(
    sym: u32,
    name: &'static str,
    command: Command,
    title: &'static str,
    group: &'static str,
) -> Key {
    Key {
        sym,
        name,
        command,
        title,
        group,
    }
}

const fn start(
    sym: u32,
    name: &'static str,
    line: &'static str,
    title: &'static str,
    group: &'static str,
) -> Key {
    key(sym, name, Command::Start(line), title, group)
}

const HUB: &str = "hub";
const WINDOWS: &str = "windows";
const SPACES: &str = "workspaces";
const PROGRAMS: &str = "programs";
const SYSTEM: &str = "system";

/// With the command key held. The workspaces have a rule of their own.
const KEYS: &[Key] = &[
    start(
        k::KEY_space,
        "Mod+Space",
        "niwoe-ctl hub toggle",
        "Open or close the Hub",
        HUB,
    ),
    start(
        k::KEY_v,
        "Mod+Ctrl+V",
        "niwoe-ctl clipboard toggle",
        "Clipboard history",
        HUB,
    ),
    start(
        k::KEY_s,
        "Mod+S",
        "niwoe-ctl quick-settings toggle",
        "Open or close the side panel",
        HUB,
    ),
    start(
        k::KEY_i,
        "Mod+I",
        "niwoe-ctl settings open",
        "Open settings",
        HUB,
    ),
    start(
        k::KEY_n,
        "Mod+N",
        "niwoe-ctl notifications toggle",
        "Open or close notifications",
        HUB,
    ),
    key(k::KEY_q, "Mod+Q", Command::Close, "Close window", WINDOWS),
    key(k::KEY_f, "Mod+F", Command::Fill, "Maximize window", WINDOWS),
    key(
        k::KEY_f,
        "Mod+Shift+F",
        Command::Fullscreen,
        "Fullscreen",
        WINDOWS,
    ),
    key(
        k::KEY_m,
        "Mod+M",
        Command::Minimize,
        "Minimize window",
        WINDOWS,
    ),
    key(
        k::KEY_Left,
        "Mod+Left",
        Command::Push(-1, 0),
        "Window to the left side",
        WINDOWS,
    ),
    key(
        k::KEY_Right,
        "Mod+Right",
        Command::Push(1, 0),
        "Window to the right side",
        WINDOWS,
    ),
    key(
        k::KEY_Up,
        "Mod+Up",
        Command::Push(0, -1),
        "Window up or maximized",
        WINDOWS,
    ),
    key(
        k::KEY_Down,
        "Mod+Down",
        Command::Push(0, 1),
        "Window down or free again",
        WINDOWS,
    ),
    start(
        k::KEY_plus,
        "Mod+Alt+Plus",
        "niwoe-screenshot --magnify",
        "Magnifier",
        SYSTEM,
    ),
    key(
        k::KEY_plus,
        "Mod+Plus",
        Command::Widen(true),
        "Make window wider",
        WINDOWS,
    ),
    key(
        k::KEY_minus,
        "Mod+Minus",
        Command::Widen(false),
        "Make window narrower",
        WINDOWS,
    ),
    key(
        k::KEY_Tab,
        "Mod+Tab",
        Command::Next,
        "Switch to the next window",
        WINDOWS,
    ),
    key(
        k::KEY_t,
        "Mod+T",
        Command::Arrange,
        "Windows side by side or free",
        WINDOWS,
    ),
    start(
        k::KEY_Return,
        "Mod+Return",
        "niwoe-ctl launch terminal",
        "Open terminal",
        PROGRAMS,
    ),
    start(
        k::KEY_b,
        "Mod+B",
        "niwoe-ctl launch browser",
        "Open browser",
        PROGRAMS,
    ),
    start(
        k::KEY_e,
        "Mod+E",
        "niwoe-ctl launch files",
        "Open files",
        PROGRAMS,
    ),
    start(k::KEY_l, "Mod+L", "niwoe-lock", "Lock screen", SYSTEM),
    key(
        k::KEY_e,
        "Mod+Shift+E",
        Command::Quit,
        "End session",
        SYSTEM,
    ),
];

/// Without the command key.
const ALONE: &[Key] = &[
    start(
        k::KEY_space,
        "Alt+Space",
        "niwoe-ctl search toggle",
        "Open or close the search",
        HUB,
    ),
    start(
        k::KEY_Print,
        "Print",
        "niwoe-ctl screenshot area",
        "Take a screenshot or recording",
        SYSTEM,
    ),
    start(
        k::KEY_Print,
        "Ctrl+Print",
        "niwoe-ctl screenshot screen",
        "Screenshot of the screen",
        SYSTEM,
    ),
    start(
        k::KEY_Print,
        "Alt+Print",
        "niwoe-ctl screenshot window",
        "Screenshot of a window",
        SYSTEM,
    ),
];

impl Key {
    fn holds(&self, held: &str) -> bool {
        self.name.split('+').any(|part| part == held)
    }

    /// How well the held keys fit: all it needs, and as few others as can be.
    fn fits(&self, keys: &ModifiersState) -> Option<usize> {
        let pairs = [
            (self.holds("Ctrl"), keys.ctrl),
            (self.holds("Alt"), keys.alt),
            (self.holds("Shift"), keys.shift),
        ];
        let lacks = pairs.iter().any(|(needs, held)| *needs && !held);
        (!lacks).then(|| pairs.iter().filter(|(needs, held)| needs != held).count())
    }
}

fn with_command(sym: u32, keys: &ModifiersState) -> Option<Command> {
    if let k::KEY_1..=k::KEY_9 = sym {
        let space = (sym - k::KEY_1) as usize;
        return Some(if keys.shift {
            Command::Send(space)
        } else {
            Command::GoTo(space)
        });
    }
    let all = KEYS.iter().filter(|key| key.sym == sym);
    let all = all.filter_map(|key| Some((key.fits(keys)?, key.command)));
    all.min_by_key(|(others, _)| *others)
        .map(|(_, command)| command)
}

fn alone(sym: u32, keys: &ModifiersState) -> Option<Command> {
    let all = ALONE.iter().filter(|_| !keys.logo);
    let mut all = all.filter(|key| key.sym == sym);
    all.find(|key| key.fits(keys) == Some(0))
        .map(|key| key.command)
}

/// All of them for the list of the shell.
pub fn listed() -> Vec<serde_json::Value> {
    let one = |name: &str, title: &str, group: &str| serde_json::json!({ "key": name, "title": title, "group": group });
    let all = KEYS.iter().chain(ALONE);
    let mut all: Vec<_> = all.map(|k| one(k.name, k.title, k.group)).collect();
    for n in 1..=crate::desk::SPACES {
        let title = format!("Go to workspace {n}");
        all.push(one(&format!("Mod+{n}"), &title, SPACES));
        let title = format!("Move window to workspace {n}");
        all.push(one(&format!("Mod+Shift+{n}"), &title, SPACES));
    }
    all
}

impl State {
    pub fn repeat(&mut self, command: Command) {
        let (delay, rate) = (self.look.keyboard.delay, self.look.keyboard.rate);
        if rate <= 0 {
            return;
        }
        let beat = Duration::from_secs_f64(1.0 / f64::from(rate));
        let timer = Timer::from_duration(Duration::from_millis(delay as u64));
        let set = self.events.insert_source(timer, move |_, (), state| {
            state.run(command);
            TimeoutAction::ToDuration(beat)
        });
        self.repeating = set.ok();
    }

    /// Any other key ends it, and letting go.
    pub fn stop_repeat(&mut self) {
        if let Some(timer) = self.repeating.take() {
            self.events.remove(timer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(ctrl: bool, alt: bool, shift: bool) -> ModifiersState {
        ModifiersState {
            ctrl,
            alt,
            shift,
            ..ModifiersState::default()
        }
    }

    #[test]
    fn only_harmless_keys_work_at_the_lock_screen() {
        let console = of_the_computer(k::KEY_XF86Switch_VT_2);
        assert_eq!(console, Some(Command::Console(2)));
        assert!(console.is_some_and(Command::when_locked));
        let louder = of_the_computer(k::KEY_XF86AudioRaiseVolume);
        assert!(louder.is_some_and(|c| c.when_locked() && c.repeats()));
        for key in [k::KEY_Return, k::KEY_q, k::KEY_space, k::KEY_1] {
            let found = with_command(key, &keys(false, false, false));
            assert!(found.is_some_and(|c| !c.when_locked()));
        }
        assert!(alone(k::KEY_Print, &keys(false, false, false)).is_some_and(|c| !c.when_locked()));
    }

    #[test]
    fn the_keys_held_choose_between_commands() {
        let shift = keys(false, false, true);
        assert_eq!(with_command(k::KEY_f, &shift), Some(Command::Fullscreen));
        let none = keys(false, false, false);
        assert_eq!(with_command(k::KEY_f, &none), Some(Command::Fill));
        assert_eq!(with_command(k::KEY_v, &none), None);
        let alt = keys(false, true, false);
        assert!(matches!(
            with_command(k::KEY_plus, &alt),
            Some(Command::Start(_))
        ));
        // The command key may be Alt itself, on another desktop
        assert_eq!(with_command(k::KEY_q, &alt), Some(Command::Close));
        assert!(alone(k::KEY_space, &alt).is_some());
        assert_eq!(alone(k::KEY_space, &shift), None);
    }

    #[test]
    fn a_held_key_does_not_mute_again_and_again() {
        for key in [
            k::KEY_XF86AudioMute,
            k::KEY_XF86AudioMicMute,
            k::KEY_XF86AudioPlay,
        ] {
            assert!(of_the_computer(key).is_some_and(|c| !c.repeats()));
        }
    }

    #[test]
    fn programs_keep_their_own_keys() {
        assert_eq!(alone(k::KEY_space, &keys(false, false, false)), None);
        assert_eq!(alone(k::KEY_q, &keys(true, false, false)), None);
        assert_eq!(alone(k::KEY_Print, &keys(false, false, true)), None);
    }
}
