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

fn with_command(key: u32, keys: &ModifiersState) -> Option<Command> {
    let shift = keys.shift;
    Some(match key {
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
        k::KEY_e if shift => Command::Quit,
        k::KEY_1..=k::KEY_9 if shift => Command::Send((key - k::KEY_1) as usize),
        k::KEY_1..=k::KEY_9 => Command::GoTo((key - k::KEY_1) as usize),
        k::KEY_Return => Command::Start("niwoe-ctl launch terminal"),
        k::KEY_b => Command::Start("niwoe-ctl launch browser"),
        k::KEY_e => Command::Start("niwoe-ctl launch files"),
        k::KEY_l => Command::Start("niwoe-lock"),
        k::KEY_space => Command::Start("niwoe-ctl hub toggle"),
        k::KEY_v if keys.ctrl => Command::Start("niwoe-ctl clipboard toggle"),
        k::KEY_s => Command::Start("niwoe-ctl quick-settings toggle"),
        k::KEY_i => Command::Start("niwoe-ctl settings open"),
        k::KEY_n => Command::Start("niwoe-ctl notifications toggle"),
        _ => return None,
    })
}

fn alone(key: u32, keys: &ModifiersState) -> Option<Command> {
    let none = !keys.shift && !keys.logo;
    Some(match key {
        k::KEY_space if none && keys.alt && !keys.ctrl => Command::Start("niwoe-ctl search toggle"),
        k::KEY_Print if none && keys.alt => Command::Start("niwoe-ctl screenshot window"),
        k::KEY_Print if none && keys.ctrl => Command::Start("niwoe-ctl screenshot screen"),
        k::KEY_Print if none => Command::Start("niwoe-ctl screenshot area"),
        _ => return None,
    })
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
