//! Which screens are plugged in, and how each is driven.

use std::error::Error;
use std::time::Instant;

use niwoe_config::OutputModeConfig;
use smithay::backend::allocator::Fourcc;
use smithay::backend::allocator::gbm::{GbmAllocator, GbmBufferFlags};
use smithay::backend::drm::compositor::DrmCompositor;
use smithay::backend::drm::exporter::gbm::{GbmFramebufferExporter, NodeFilter};
use smithay::backend::drm::{DrmDevice, DrmDeviceFd};
use smithay::output::{Mode, Output, PhysicalProperties, Subpixel};
use smithay::reexports::drm::control::connector::{self, State as Plug};
use smithay::reexports::drm::control::{Device as _, Mode as DrmMode, ModeTypeFlags, crtc};

use super::Real;
use super::edid::About;
use super::takeover::{clear_others, sender};
use crate::state::{Screen, State};

/// Tried in this order.
const FORMATS: [Fourcc; 4] = [
    Fourcc::Xrgb8888,
    Fourcc::Xbgr8888,
    Fourcc::Argb8888,
    Fourcc::Abgr8888,
];

type Compositor =
    DrmCompositor<GbmAllocator<DrmDeviceFd>, GbmFramebufferExporter<DrmDeviceFd>, (), DrmDeviceFd>;

/// A screen with a picture.
pub struct Lit {
    pub output: Output,
    pub crtc: crtc::Handle,
    about: About,
    modes: Vec<DrmMode>,
    pub compositor: Compositor,
    /// A picture is on its way, or it is too early for the next.
    pub waiting: bool,
    /// Switched off, until there is something to be seen.
    pub dark: bool,
    /// The picture on its way shows no windows, because of the lock.
    pub veiled: bool,
    /// It could not be drawn, and that has been said.
    pub failed: bool,
    /// When the last picture came.
    pub last: Option<Instant>,
    /// When the last picture was sent, while it is on its way.
    pub sent: Option<Instant>,
    /// Somebody looks after it, see `State::watch`.
    pub watched: bool,
    /// Pictures in a row that could not be sent.
    pub misses: u32,
}

impl Lit {
    /// What the screen can do may change while it is plugged in.
    fn learn_modes(&mut self, modes: &[DrmMode]) {
        if self.modes == modes {
            return;
        }
        self.modes = modes.to_vec();
        // Not the one in use: without it the screen has no size, until and
        // unless it takes another
        let now = self.output.current_mode();
        let known: Vec<Mode> = modes.iter().map(|m| Mode::from(*m)).collect();
        for old in self.output.modes() {
            if Some(old) != now && !known.contains(&old) {
                self.output.delete_mode(old);
            }
        }
        for mode in modes {
            self.output.add_mode(Mode::from(*mode));
        }
        if let Some(preferred) = choose(modes, None) {
            self.output.set_preferred(preferred.into());
        }
    }

    /// Somebody else used the screen.
    pub fn forget(&mut self) {
        if let Err(error) = self.compositor.reset_state() {
            tracing::warn!("{}: {error}", self.output.name());
        }
        (self.waiting, self.dark, self.last) = (false, false, None);
        self.sent = None;
    }
}

/// A screen that is plugged in.
struct Found {
    connector: connector::Info,
    name: String,
    about: About,
}

impl Real {
    fn find(&self) -> Vec<Found> {
        let handles = match self.drm.resource_handles() {
            Ok(handles) => handles,
            Err(error) => {
                tracing::warn!("no list of screens: {error}");
                return Vec::new();
            }
        };
        let known = handles.connectors().iter();
        let known = known.filter_map(|c| self.drm.get_connector(*c, true).ok());
        known
            .filter(|c| c.state() == Plug::Connected && !c.modes().is_empty())
            .map(|connector| Found {
                name: format!(
                    "{}-{}",
                    connector.interface().as_str(),
                    connector.interface_id()
                ),
                about: about(&self.drm, connector.handle()),
                connector,
            })
            .collect()
    }

    /// Something that can send a picture to this screen, and is free: best
    /// what sends to it already, then what sends to none.
    fn free_crtc(&self, connector: &connector::Info) -> Option<crtc::Handle> {
        let handles = self.drm.resource_handles().ok()?;
        let encoders = connector.encoders().iter();
        let encoders = encoders.filter_map(|e| self.drm.get_encoder(*e).ok());
        let already = sender(&self.drm, connector);
        let sends = |crtc: &crtc::Handle| {
            let info = self.drm.get_crtc(*crtc);
            info.is_ok_and(|info| info.mode().is_some())
        };
        encoders
            .flat_map(|e| handles.filter_crtcs(e.possible_crtcs()))
            .filter(|crtc| self.lit.iter().all(|lit| lit.crtc != *crtc))
            .min_by_key(|crtc| (Some(*crtc) != already, sends(crtc)))
    }

    fn light(
        &mut self,
        found: Found,
        wanted: Option<&OutputModeConfig>,
    ) -> Result<Output, Box<dyn Error>> {
        let output = found.output();
        let Found {
            connector,
            name,
            about,
        } = found;
        let crtc = self.free_crtc(&connector).ok_or("too many screens")?;
        let mode = choose(connector.modes(), wanted).ok_or("no size")?;
        output.change_current_state(Some(mode.into()), None, None, None);
        let surface = self.drm.create_surface(crtc, mode, &[connector.handle()])?;
        let flags = GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT;
        let formats = self.renderer.egl_context().dmabuf_render_formats().clone();
        let compositor = DrmCompositor::new(
            &output,
            surface,
            None,
            GbmAllocator::new(self.gbm.clone(), flags),
            GbmFramebufferExporter::new(self.gbm.clone(), NodeFilter::All),
            FORMATS,
            formats,
            self.drm.cursor_size(),
            Some(self.gbm.clone()),
        )?;
        let (w, h) = mode.size();
        tracing::info!("{name}: {w}x{h}, {} Hz", mode.vrefresh());
        self.lit.push(Lit {
            output: output.clone(),
            crtc,
            about,
            modes: connector.modes().to_vec(),
            compositor,
            waiting: false,
            dark: false,
            veiled: false,
            failed: false,
            last: None,
            sent: None,
            watched: false,
            misses: 0,
        });
        Ok(output)
    }
}

fn about(drm: &DrmDevice, connector: connector::Handle) -> About {
    let read = || {
        let all = drm.get_properties(connector).ok()?;
        all.iter().find_map(|(id, value)| {
            let info = drm.get_property(*id).ok()?;
            if info.name().to_str() != Ok("EDID") {
                return None;
            }
            let blob = info.value_type().convert_value(*value).as_blob()?;
            drm.get_property_blob(blob).ok()
        })
    };
    About::read(&read().unwrap_or_default())
}

impl Found {
    fn output(&self) -> Output {
        let Self {
            connector,
            name,
            about,
        } = self;
        let (w, h) = connector.size().unwrap_or((0, 0));
        let output = Output::new(
            name.clone(),
            PhysicalProperties {
                size: (w as i32, h as i32).into(),
                subpixel: Subpixel::Unknown,
                make: about.make.clone(),
                model: about.model.clone(),
                serial_number: about.serial.clone(),
            },
        );
        for mode in connector.modes() {
            output.add_mode(Mode::from(*mode));
        }
        if let Some(preferred) = choose(connector.modes(), None) {
            output.set_preferred(preferred.into());
        }
        output
    }
}

/// The size the user wants, at the rate nearest to what was wanted, else
/// what the screen itself prefers.
fn choose(modes: &[DrmMode], wanted: Option<&OutputModeConfig>) -> Option<DrmMode> {
    let rate = |mode: &DrmMode| Mode::from(*mode).refresh;
    let as_wanted = wanted.and_then(|wanted| {
        let size = (wanted.width, wanted.height);
        let fits = modes.iter().filter(|m| {
            let (w, h) = m.size();
            (i32::from(w), i32::from(h)) == size
        });
        match wanted.refresh_millihz {
            Some(hz) => fits.min_by_key(|m| (rate(m) - hz).abs()),
            None => fits.max_by_key(|m| rate(m)),
        }
    });
    let preferred = |m: &&DrmMode| m.mode_type().contains(ModeTypeFlags::PREFERRED);
    as_wanted
        .or_else(|| modes.iter().find(preferred))
        .or_else(|| modes.first())
        .copied()
}

impl State {
    /// The screens that are there, but off by choice.
    pub fn switched_off(&self) -> &[Output] {
        match &self.screen {
            Screen::Real(real) => &real.off,
            _ => &[],
        }
    }

    /// Screens are plugged in, but none can be used.
    pub(super) fn is_blind(&mut self) -> bool {
        self.real()
            .is_some_and(|real| real.lit.is_empty() && !real.find().is_empty())
    }

    /// Look which screens are there, and give each a picture.
    pub fn scan_screens(&mut self) {
        let Some(real) = self.real().filter(|r| r.drm.is_active()) else {
            return;
        };
        let mut found = real.find();
        let on = |f: &Found| self.screen_kept(&f.name).is_none_or(|kept| kept.enabled);
        // Not all can be off: nobody could switch one on again
        let mut off = Vec::new();
        if found.iter().any(on) {
            (found, off) = found.into_iter().partition(on);
        }
        if let Some(real) = self.real() {
            real.off = off.iter().map(Found::output).collect();
        }
        self.leave_dark(&found);
        if let Some(real) = self.real().filter(|r| r.drm.is_atomic()) {
            let wanted: Vec<_> = found.iter().map(|f| f.connector.handle()).collect();
            let ours: Vec<_> = real.lit.iter().map(|lit| lit.crtc).collect();
            clear_others(&mut real.drm, &wanted, &ours);
        }
        for found in found {
            let known = |lit: &Lit| lit.output.name() == found.name;
            let kept = self.screen_kept(&found.name);
            let wanted = kept.and_then(|kept| kept.mode.clone());
            let name = found.name.clone();
            let Some(real) = self.real() else { return };
            if let Some(lit) = real.lit.iter_mut().find(|lit| known(lit)) {
                // The window of a virtual machine has another size by now
                lit.learn_modes(found.connector.modes());
                continue;
            }
            match real.light(found, wanted.as_ref()) {
                Ok(output) => self.add_monitor(output),
                Err(error) => tracing::warn!("no picture on {name}: {error}"),
            }
        }
        if self.monitors.is_empty() {
            self.stand_in();
        }
        self.use_kept_screens();
    }

    /// Take leave of the screens that are gone, or are another one now.
    fn leave_dark(&mut self, found: &[Found]) {
        let Some(real) = self.real() else { return };
        let there = |lit: &Lit| {
            let same = |f: &Found| f.name == lit.output.name() && f.about == lit.about;
            found.iter().any(same)
        };
        let (stay, gone) = std::mem::take(&mut real.lit).into_iter().partition(there);
        real.lit = stay;
        let gone: Vec<Lit> = gone;
        for mut lit in gone {
            tracing::info!("{} is gone", lit.output.name());
            if let Err(error) = lit.compositor.clear() {
                tracing::debug!("{}: {error}", lit.output.name());
            }
            self.remove_monitor(&lit.output);
        }
    }

    /// Without any screen the windows still need a place.
    fn stand_in(&mut self) {
        let output = crate::nested::output("none");
        let mode = Mode {
            size: (1280, 720).into(),
            refresh: 60_000,
        };
        output.change_current_state(Some(mode), None, None, None);
        self.add_monitor(output);
        self.monitors[0].absent = true;
    }

    /// Drive a screen as wanted. Whether it can do that.
    pub fn use_mode(&mut self, name: &str, wanted: Option<&OutputModeConfig>) -> bool {
        let Some(real) = self.real() else {
            return false;
        };
        let Some(lit) = real.lit.iter_mut().find(|l| l.output.name() == name) else {
            return false;
        };
        let Some(mode) = choose(&lit.modes, wanted) else {
            return false;
        };
        let (w, h) = mode.size();
        let fits = |m: &OutputModeConfig| (m.width, m.height) == (w.into(), h.into());
        if !wanted.is_none_or(fits) {
            return false;
        }
        let now = Mode::from(mode);
        if lit.output.current_mode() != Some(now) {
            if let Err(error) = lit.compositor.use_mode(mode) {
                tracing::warn!("{name} does not do {w}x{h}: {error}");
                return false;
            }
            lit.output.change_current_state(Some(now), None, None, None);
            self.dirty = true;
        }
        true
    }
}
