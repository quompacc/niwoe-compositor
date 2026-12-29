//! The compositor of NIWOE.
//!
//! `niwoe-compositor [PROGRAM …]` opens a window with a desktop in it.
//! `niwoe-compositor --session [PROGRAM …]` takes the screens of the computer,
//! from a console without a desktop.
//! `niwoe-compositor --probe SCRIPT` runs without a screen, see `probe.rs`.

mod capture;
mod cursor;
mod desk;
mod fences;
mod glass;
mod handlers;
mod hold;
mod hud;
mod input;
mod ipc;
mod keys;
mod layers;
mod lock;
mod look;
mod monitors;
mod nested;
mod paint;
mod previews;
mod probe;
mod real;
mod scene;
mod screen;
mod shadow;
mod state;
mod windows;
mod x11;

/// What is told if nobody asks for more. The two of Smithay warn about what
/// is as it should be: elogind makes us master of the graphics card, and a
/// mode it took from the console is not ours to destroy.
const LOG: &str = "warn,niwoe_compositor=info,smithay::backend::drm::device::fd=error,\
    smithay::backend::drm::surface::atomic=error";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env();
    tracing_subscriber::fmt()
        .with_env_filter(filter.unwrap_or_else(|_| LOG.into()))
        .with_writer(std::io::stderr)
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag, script] if flag == "--probe" => probe::run(script),
        [flag, programs @ ..] if flag == "--session" => real::run(programs),
        programs => nested::run(programs),
    }
}
