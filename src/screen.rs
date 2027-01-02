//! The screens as the user set them: scale, rotation, place, and whether
//! they are off.
//!
//! The settings page tries a change through `ipc.rs` first. What the user
//! keeps is in the settings file, and is read from there with the next start.

use niri_ipc::{
    ModeToSet, OutputAction, OutputConfigChanged, PositionToSet, ScaleToSet, Transform as TurnToSet,
};
use niwoe_config::{OutputEntry, OutputModeConfig, OutputPositionConfig};
use smithay::output::Scale;
use smithay::utils::{Logical, Physical, Point, Raw, Size, Transform};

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

fn mode_asked(mode: &ModeToSet) -> Option<OutputModeConfig> {
    let ModeToSet::Specific(mode) = mode else {
        return None;
    };
    Some(OutputModeConfig {
        width: mode.width.into(),
        height: mode.height.into(),
        refresh_millihz: mode.refresh.map(|hz| (hz * 1000.0).round() as i32),
    })
}

/// A scale that makes things about as large as on other screens, for one the
/// user has not set. `size` is in millimetres, and often made up.
fn comfortable(pixels: Size<i32, Physical>, size: Size<i32, Raw>) -> f64 {
    /// Dots per inch at which nothing is enlarged.
    const PLAIN: f64 = 110.0;
    /// Smaller than that nothing fits on the screen.
    const ROOM: f64 = 720.0;
    /// Up to Full HD there is no room to give away: on a laptop it is dense
    /// enough for a quarter more, which nobody wants there.
    const FULL_HD: f64 = 1920.0;
    let (w, h) = (f64::from(pixels.w), f64::from(pixels.h));
    let (mm_w, mm_h) = (f64::from(size.w), f64::from(size.h));
    if mm_w < 50.0 || mm_h < 50.0 || w.max(h) <= FULL_HD {
        return 1.0;
    }
    let density = w.hypot(h) / (mm_w.hypot(mm_h) / 25.4);
    let quarters = (density / PLAIN * 4.0).round() / 4.0;
    let most = (w.min(h) / ROOM * 4.0).floor() / 4.0;
    quarters.min(most).clamp(1.0, 3.0)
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
            self.use_mode(&name, kept.as_ref().and_then(|k| k.mode.as_ref()));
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
            OutputAction::Mode { mode } => {
                let wanted = mode_asked(&mode);
                if !self.is_current(at, wanted.as_ref()) && !self.use_mode(name, wanted.as_ref()) {
                    return Err("the screen does not do that".into());
                }
            }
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

    fn natural_scale(&self, at: usize) -> f64 {
        match &self.screen {
            Screen::Real(_) => {
                let output = self.output(at);
                let mode = output.current_mode().map(|mode| mode.size);
                comfortable(mode.unwrap_or_default(), output.physical_properties().size)
            }
            Screen::Nested(backend) => backend.scale_factor(),
            Screen::Hidden(_) => 1.0,
        }
    }

    /// A window has the size it has, so there is no other mode to choose.
    fn is_current(&self, at: usize, wanted: Option<&OutputModeConfig>) -> bool {
        let real = matches!(self.screen, Screen::Real(_));
        let now = self.output(at).current_mode().map(|mode| mode.size);
        let fits = |w: &OutputModeConfig| now == Some((w.width, w.height).into());
        !real && wanted.is_none_or(fits)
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
        self.beat_unseen();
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
    fn a_new_screen_gets_a_comfortable_scale() {
        let scale = |pixels: (i32, i32), size: (i32, i32)| comfortable(pixels.into(), size.into());
        // 27 inches with 4K, 24 inches with Full HD, a dense laptop
        assert_eq!(scale((3840, 2160), (597, 336)), 1.5);
        assert_eq!(scale((1920, 1080), (531, 299)), 1.0);
        assert_eq!(scale((2880, 1800), (302, 189)), 2.25);
        // Laptops with Full HD, of 15.6, 14 and 13.3 inches, one turned
        assert_eq!(scale((1920, 1080), (344, 194)), 1.0);
        assert_eq!(scale((1920, 1200), (302, 189)), 1.0);
        assert_eq!(scale((1920, 1080), (294, 165)), 1.0);
        assert_eq!(scale((1080, 1920), (194, 344)), 1.0);
        // A virtual machine, and a projector that says nothing
        assert_eq!(scale((1280, 800), (0, 0)), 1.0);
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
