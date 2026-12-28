//! The look the user chose in the settings of NIWOE: colours, and whether
//! things are square ("Kompakt") or round ("Schwebend"). Measures and
//! drawing come from the crates all NIWOE programs share.

use niwoe_config::{CursorConfig, NiwoeConfig};
use niwoe_scene::Style;
use niwoe_sys::inotify::{self, Followed};
use niwoe_tokens::{Color, Palette, Spacing, Taskbar, corners};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction};

use crate::state::State;

/// Where a held window would go, over what lies there.
const PLACE_ALPHA: u8 = 61;

pub struct Look {
    pub palette: Palette,
    /// Between windows side by side.
    pub gap: f64,
    pub cursor: CursorConfig,
    /// A name of xkb, empty for the system's.
    pub keyboard: String,
}

/// As the renderer takes it: red first, premultiplied.
pub fn premultiplied(color: Color) -> [f32; 4] {
    let alpha = f32::from(color.a) / 255.0;
    let part = |v: u8| f32::from(v) / 255.0 * alpha;
    [part(color.r), part(color.g), part(color.b), alpha]
}

impl Look {
    pub fn load() -> Self {
        let config = NiwoeConfig::load();
        let general = &config.general;
        let square = general.layout.is_compact();
        corners::set_square(square);
        let (style, _) = Style::load_with_font(&general.theme, general.access);
        let gap = if square {
            Taskbar::DEFAULT.window_gap
        } else {
            Spacing::DEFAULT.sm
        };
        Self {
            palette: style.palette,
            gap: gap.into(),
            cursor: config.cursor.clone().unwrap_or_default(),
            keyboard: keyboard_layout().unwrap_or_default(),
        }
    }

    pub fn ground(&self) -> [f32; 4] {
        premultiplied(self.palette.background)
    }

    /// The line round a window.
    pub fn line(&self, active: bool) -> [f32; 4] {
        premultiplied(if active {
            self.palette.accent
        } else {
            self.palette.border
        })
    }

    pub fn place(&self) -> [f32; 4] {
        premultiplied(Color {
            a: PLACE_ALPHA,
            ..self.palette.accent
        })
    }
}

/// Take over a new look as soon as the settings write it.
pub fn follow(events: &LoopHandle<'static, State>) {
    let followed = Followed::new(Some(&niwoe_config::config_directory()));
    let fd = match followed.and_then(|f| f.events()) {
        Ok(fd) => fd,
        Err(error) => return tracing::warn!("the look will not follow the settings: {error}"),
    };
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let added = events.insert_source(source, |_, fd, state| {
        let mut changed = false;
        inotify::each(std::os::fd::AsFd::as_fd(&**fd), |event| {
            changed |= event.config
        });
        if changed {
            state.set_look(Look::load());
        }
        Ok(PostAction::Continue)
    });
    if let Err(error) = added {
        tracing::warn!("the look will not follow the settings: {error}");
    }
}

/// The layout chosen in the settings.
fn keyboard_layout() -> Option<String> {
    let path = niwoe_config::config_directory().join("config.toml");
    let text = std::fs::read_to_string(path).ok()?;
    let line = text
        .lines()
        .find_map(|l| l.strip_prefix("keyboard_layout"))?;
    let name = line.split('"').nth(1)?;
    // Without a layout of that name there would be no keyboard at all
    let known = std::path::Path::new("/usr/share/X11/xkb/symbols").join(name);
    (!name.is_empty() && known.is_file()).then(|| name.to_owned())
}
