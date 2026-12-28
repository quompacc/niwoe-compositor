//! The screen as the user set it: scale, rotation, and whether it is off.
//!
//! The settings page tries a change through `ipc.rs` first. What the user
//! keeps is in the settings file, and is read from there with the next start.

use niri_ipc::{
    ConfiguredMode, ModeToSet, OutputAction, OutputConfigChanged, ScaleToSet,
    Transform as TurnToSet,
};
use niwoe_config::OutputEntry;
use smithay::output::Scale;
use smithay::utils::{Logical, Point, Size, Transform};

use crate::state::{Screen, State};

/// What can still be used, however a wrong number got here.
const SCALES: std::ops::RangeInclusive<f64> = 0.5..=5.0;
/// Programs are told the scale in these steps.
const STEPS: f64 = 120.0;

pub fn turn_told(turn: Transform) -> TurnToSet {
    match turn {
        Transform::Normal => TurnToSet::Normal,
        Transform::_90 => TurnToSet::_90,
        Transform::_180 => TurnToSet::_180,
        Transform::_270 => TurnToSet::_270,
        Transform::Flipped => TurnToSet::Flipped,
        Transform::Flipped90 => TurnToSet::Flipped90,
        Transform::Flipped180 => TurnToSet::Flipped180,
        Transform::Flipped270 => TurnToSet::Flipped270,
    }
}

fn turn_asked(turn: TurnToSet) -> Transform {
    match turn {
        TurnToSet::Normal => Transform::Normal,
        TurnToSet::_90 => Transform::_90,
        TurnToSet::_180 => Transform::_180,
        TurnToSet::_270 => Transform::_270,
        TurnToSet::Flipped => Transform::Flipped,
        TurnToSet::Flipped90 => Transform::Flipped90,
        TurnToSet::Flipped180 => Transform::Flipped180,
        TurnToSet::Flipped270 => Transform::Flipped270,
    }
}

/// The rotation as the settings file writes it.
fn turn_kept(turn: Option<&str>) -> Transform {
    match turn {
        Some("90") => Transform::_90,
        Some("180") => Transform::_180,
        Some("270") => Transform::_270,
        _ => Transform::Normal,
    }
}

fn usable(scale: f64) -> Option<f64> {
    let stepped = (scale * STEPS).round() / STEPS;
    SCALES.contains(&stepped).then_some(stepped)
}

impl State {
    /// The settings for the screen there is.
    fn screen_kept(&self) -> Option<&OutputEntry> {
        let name = self.output.name();
        self.look.outputs.iter().find(|entry| entry.name == name)
    }

    /// Whether the user chose a scale, so nobody else does.
    pub fn is_scale_chosen(&self) -> bool {
        self.screen_kept().is_some()
    }

    /// Set the screen up as kept in the settings.
    pub fn use_kept_screen(&mut self) {
        let Some(kept) = self.screen_kept() else {
            return;
        };
        let turn = turn_kept(kept.transform.as_deref());
        self.set_screen(usable(kept.scale), Some(turn));
    }

    fn set_screen(&mut self, scale: Option<f64>, turn: Option<Transform>) {
        let scale = scale.map(Scale::Fractional);
        self.output.change_current_state(None, turn, scale, None);
        self.drawn_cursor = None;
        self.screen_changed();
    }

    /// Try something, until it is kept or taken back.
    pub fn configure_screen(
        &mut self,
        name: &str,
        action: OutputAction,
    ) -> Result<OutputConfigChanged, String> {
        if name != self.output.name() {
            return Ok(OutputConfigChanged::OutputWasMissing);
        }
        match action {
            OutputAction::Scale { scale } => {
                let scale = match scale {
                    ScaleToSet::Specific(scale) => scale,
                    ScaleToSet::Automatic => self.natural_scale(),
                };
                let scale = usable(scale).ok_or("not a usable scale")?;
                self.set_screen(Some(scale), None);
            }
            OutputAction::Transform { transform } => {
                self.set_screen(None, Some(turn_asked(transform)));
            }
            // A single screen is where it is
            OutputAction::Position { .. } => {}
            OutputAction::Mode { mode } if self.is_current(&mode) => {}
            other => return Err(format!("not possible here: {other:?}")),
        }
        Ok(OutputConfigChanged::Applied)
    }

    fn natural_scale(&self) -> f64 {
        match &self.screen {
            Screen::Nested(backend) => backend.scale_factor(),
            Screen::Hidden(_) => 1.0,
        }
    }

    /// A window has the size it has, so there is no other mode to choose.
    fn is_current(&self, mode: &ModeToSet) -> bool {
        let ModeToSet::Specific(ConfiguredMode { width, height, .. }) = *mode else {
            return true;
        };
        let size = self.output.current_mode().map(|mode| mode.size);
        size == Some((i32::from(width), i32::from(height)).into())
    }

    /// The size of the desk before it is turned.
    pub fn unturned(&self) -> Size<i32, Logical> {
        let screen = self.desk.screen();
        let size = Size::from((screen.w as i32, screen.h as i32));
        self.output.current_transform().transform_size(size)
    }

    /// Where on the desk a point of the unturned screen is.
    pub fn turned(&self, at: Point<f64, Logical>) -> Point<f64, Logical> {
        let turn = self.output.current_transform();
        turn.transform_point_in(at, &self.unturned().to_f64())
    }

    // ---- Off -----------------------------------------------------------------

    /// Nothing is shown until somebody touches something. Programs do not
    /// draw meanwhile.
    pub fn sleep(&mut self) {
        self.asleep = true;
        self.dirty = true;
    }

    pub fn wake(&mut self) {
        if std::mem::take(&mut self.asleep) {
            self.dirty = true;
        }
    }

    /// Someone is there.
    pub fn touched(&mut self) {
        self.protocols.idle.notify_activity(&self.seat);
        self.wake();
    }

    /// What is seen where nothing is.
    pub fn ground(&self) -> [f32; 4] {
        if self.asleep {
            return [0.0, 0.0, 0.0, 1.0];
        }
        self.look.ground()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_usable_scale_is_taken() {
        assert_eq!(usable(1.5), Some(1.5));
        assert_eq!(usable(1.334), Some(160.0 / 120.0));
        for wrong in [0.0, -1.0, 100.0, f64::NAN, f64::INFINITY] {
            assert_eq!(usable(wrong), None);
        }
    }

    #[test]
    fn rotations_mean_the_same_in_the_settings_and_when_asked() {
        for (kept, asked) in [
            (Some("90"), TurnToSet::_90),
            (Some("180"), TurnToSet::_180),
            (Some("270"), TurnToSet::_270),
            (None, TurnToSet::Normal),
        ] {
            assert_eq!(turn_kept(kept), turn_asked(asked));
            assert_eq!(turn_told(turn_asked(asked)), asked);
        }
    }
}
