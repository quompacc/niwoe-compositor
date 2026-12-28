//! The screens as the user set them: scale, rotation, place, and whether
//! they are off.
//!
//! The settings page tries a change through `ipc.rs` first. What the user
//! keeps is in the settings file, and is read from there with the next start.

use niri_ipc::{
    ConfiguredMode, ModeToSet, OutputAction, OutputConfigChanged, PositionToSet, ScaleToSet,
    Transform as TurnToSet,
};
use niwoe_config::{OutputEntry, OutputPositionConfig};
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
    /// The settings for a screen.
    pub fn screen_kept(&self, name: &str) -> Option<&OutputEntry> {
        self.look.outputs.iter().find(|entry| entry.name == name)
    }

    /// Set every screen up as kept in the settings.
    pub fn use_kept_screens(&mut self) {
        for at in 0..self.monitors.len() {
            let name = self.output(at).name();
            let kept = self.screen_kept(&name).cloned();
            let scale = kept.as_ref().and_then(|k| usable(k.scale));
            let scale = scale.unwrap_or_else(|| self.natural_scale(at));
            let turn = kept.as_ref().map(|k| turn_kept(k.transform.as_deref()));
            let turn = turn.unwrap_or(Transform::Normal);
            self.set_screen(at, Some(scale), Some(turn));
        }
        self.lay_out_screens();
    }

    fn set_screen(&mut self, at: usize, scale: Option<f64>, turn: Option<Transform>) {
        let scale = scale.map(Scale::Fractional);
        self.output(at)
            .change_current_state(None, turn, scale, None);
        self.drawn_cursors.clear();
    }

    /// Try something, until it is kept or taken back.
    pub fn configure_screen(
        &mut self,
        name: &str,
        action: OutputAction,
    ) -> Result<OutputConfigChanged, String> {
        let Some(at) = self.monitor_named(name) else {
            return Ok(OutputConfigChanged::OutputWasMissing);
        };
        match action {
            OutputAction::Scale { scale } => {
                let scale = match scale {
                    ScaleToSet::Specific(scale) => scale,
                    ScaleToSet::Automatic => self.natural_scale(at),
                };
                let scale = usable(scale).ok_or("not a usable scale")?;
                self.set_screen(at, Some(scale), None);
            }
            OutputAction::Transform { transform } => {
                self.set_screen(at, None, Some(turn_asked(transform)));
            }
            OutputAction::Position { position } => {
                self.try_position(name, position);
            }
            OutputAction::Mode { mode } if self.is_current(at, &mode) => {}
            other => return Err(format!("not possible here: {other:?}")),
        }
        self.lay_out_screens();
        Ok(OutputConfigChanged::Applied)
    }

    /// As if it were in the settings, until those are read again.
    fn try_position(&mut self, name: &str, position: PositionToSet) {
        let position = match position {
            PositionToSet::Automatic => OutputPositionConfig::Auto,
            PositionToSet::Specific(to) => OutputPositionConfig::Coord { x: to.x, y: to.y },
        };
        let known = self
            .look
            .outputs
            .iter()
            .position(|entry| entry.name == name);
        let at = known.unwrap_or_else(|| {
            let at = self.monitor_named(name).unwrap_or(0);
            let scale = self.output(at).current_scale().fractional_scale();
            let entry = OutputEntry::defaults_for(name);
            self.look.outputs.push(OutputEntry { scale, ..entry });
            self.look.outputs.len() - 1
        });
        self.look.outputs[at].position = position;
    }

    fn natural_scale(&self, _at: usize) -> f64 {
        match &self.screen {
            Screen::Nested(backend) => backend.scale_factor(),
            Screen::Hidden(_) => 1.0,
        }
    }

    /// A window has the size it has, so there is no other mode to choose.
    fn is_current(&self, at: usize, mode: &ModeToSet) -> bool {
        let ModeToSet::Specific(ConfiguredMode { width, height, .. }) = *mode else {
            return true;
        };
        let size = self.output(at).current_mode().map(|mode| mode.size);
        size == Some((i32::from(width), i32::from(height)).into())
    }

    /// The size of the first screen before it is turned.
    pub fn unturned(&self) -> Size<i32, Logical> {
        let screen = self.desk.places()[0].screen;
        let size = Size::from((screen.w as i32, screen.h as i32));
        self.output(0).current_transform().transform_size(size)
    }

    /// Where on the desk a point of the unturned first screen is.
    pub fn turned(&self, at: Point<f64, Logical>) -> Point<f64, Logical> {
        let turn = self.output(0).current_transform();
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
