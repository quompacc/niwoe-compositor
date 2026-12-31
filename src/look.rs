//! The look the user chose in the settings of NIWOE: colours, and whether
//! things are square ("Kompakt") or round ("Schwebend"), and what else the
//! settings say about keyboard, pointer and screens. Measures and
//! drawing come from the crates all NIWOE programs share.

use niwoe_config::{CursorConfig, NiwoeConfig, OutputEntry};
use niwoe_scene::Style;
use niwoe_sys::inotify::{self, Followed};
use niwoe_tokens::{Color, Elevation, Interaction, Palette, Radius, Spacing, Taskbar, corners};
use smithay::input::keyboard::XkbConfig;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction};

use crate::shadow::Cast;
use crate::state::State;

/// What the settings page shows as long as nothing is chosen.
const REPEAT_DELAY: u32 = 600;
const REPEAT_RATE: u32 = 25;

/// How the keyboard is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyboard {
    /// A name of xkb, empty for the system's.
    pub layout: String,
    /// One of the layout's variants, or empty.
    pub variant: String,
    /// Milliseconds before a held key repeats.
    pub delay: i32,
    /// Repeats a second.
    pub rate: i32,
}

impl Keyboard {
    pub fn keys(&self) -> XkbConfig<'_> {
        XkbConfig {
            layout: &self.layout,
            variant: &self.variant,
            ..XkbConfig::default()
        }
    }
}

/// How mouse and touchpad are set. `None` leaves it to the device.
#[derive(Debug, Clone, PartialEq)]
pub struct Pointing {
    /// From -1 to 1.
    pub mouse_speed: Option<f64>,
    pub touchpad_speed: Option<f64>,
    pub tap: Option<bool>,
    pub natural_scroll: Option<bool>,
}

pub struct Look {
    /// "Kompakt" rather than "Schwebend".
    square: bool,
    pub palette: Palette,
    /// Between windows side by side.
    pub gap: f64,
    pub cursor: CursorConfig,
    pub keyboard: Keyboard,
    pub pointing: Pointing,
    /// The screens as the user set them.
    pub outputs: Vec<OutputEntry>,
    /// Windows stand side by side at first.
    pub side_by_side: bool,
    /// The names of the first workspaces.
    pub spaces: Vec<String>,
}

/// As the renderer takes it: red first, premultiplied.
pub fn premultiplied(color: Color) -> [f32; 4] {
    let alpha = f32::from(color.a) / 255.0;
    let part = |v: u8| f32::from(v) / 255.0 * alpha;
    [part(color.r), part(color.g), part(color.b), alpha]
}

impl Look {
    pub fn load() -> Self {
        Self::new(NiwoeConfig::load())
    }

    /// What the settings say now, unless they cannot be read.
    fn read_again() -> Option<Self> {
        let mut config = NiwoeConfig::default();
        match config.reload() {
            Ok(()) => Some(Self::new(config)),
            Err(error) => {
                tracing::warn!("the settings stay as they were: {error}");
                None
            }
        }
    }

    fn new(config: NiwoeConfig) -> Self {
        let general = &config.general;
        let square = general.layout.is_compact();
        corners::set_square(square);
        let (style, _) = Style::load_with_font(&general.theme, general.access);
        let gap = if square {
            Taskbar::DEFAULT.window_gap
        } else {
            Spacing::DEFAULT.sm
        };
        let input = config.input;
        let layout = known_layout(input.keyboard_layout);
        let variant = input.keyboard_variant.filter(|_| layout.is_some());
        Self {
            square,
            palette: style.palette,
            gap: gap.into(),
            cursor: config.cursor.clone().unwrap_or_default(),
            pointing: Pointing {
                mouse_speed: input.mouse_speed,
                touchpad_speed: input.touchpad_speed,
                tap: input.touchpad_tap,
                natural_scroll: input.touchpad_natural_scroll,
            },
            keyboard: Keyboard {
                delay: input.repeat_delay.unwrap_or(REPEAT_DELAY).min(5_000) as i32,
                rate: input.repeat_rate.unwrap_or(REPEAT_RATE).min(200) as i32,
                layout: layout.unwrap_or_default(),
                variant: variant.unwrap_or_default(),
            },
            outputs: config.outputs,
            side_by_side: general.side_by_side,
            spaces: config.workspaces.into_iter().map(|w| w.name).collect(),
        }
    }

    pub fn ground(&self) -> [f32; 4] {
        premultiplied(self.palette.background)
    }

    /// How round the corners of a window are.
    pub fn corner(&self) -> i32 {
        corners::radius(Radius::DEFAULT.lg)
    }

    /// The line round a window.
    pub fn line(&self, active: bool) -> [f32; 4] {
        premultiplied(if active {
            self.palette.accent
        } else {
            self.palette.border
        })
    }

    /// The shadow of a window that lies free (`lifted`) or beside others. In
    /// "Kompakt" those are too close together for one.
    pub fn shadow(&self, lifted: bool, active: bool) -> Option<Cast> {
        let level = match (lifted, self.square) {
            (true, _) => Elevation::CARD,
            (false, false) => Elevation::WINDOW,
            (false, true) => return None,
        };
        let part = if active {
            1.0
        } else {
            Elevation::WINDOW_INACTIVE
        };
        let light = self.palette.is_light();
        Some(Cast {
            level,
            strength: level.alpha(light) * part,
            grain: Elevation::grain(light),
        })
    }

    /// Where a held window would go, over what lies there.
    pub fn place(&self) -> [f32; 4] {
        premultiplied(Interaction::DEFAULT.accent_idle(self.palette.accent))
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
        if changed && let Some(look) = Look::read_again() {
            state.set_look(look);
        }
        Ok(PostAction::Continue)
    });
    if let Err(error) = added {
        tracing::warn!("the look will not follow the settings: {error}");
    }
}

/// The layout chosen in the settings, or several with commas between.
fn known_layout(name: Option<String>) -> Option<String> {
    let name = name.filter(|name| !name.is_empty())?;
    // Without a layout of that name there would be no keyboard at all
    let symbols = std::path::Path::new("/usr/share/X11/xkb/symbols");
    let known = name.split(',').all(|one| symbols.join(one).is_file());
    known.then_some(name)
}
