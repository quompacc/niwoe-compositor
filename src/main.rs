//! The compositor of NIWOE.
//!
//! `niwoe-compositor [PROGRAM …]` opens a window with a desktop in it.
//! `niwoe-compositor --probe SCRIPT` runs without a screen, see `probe.rs`.

mod capture;
mod cursor;
mod desk;
mod glass;
mod handlers;
mod hud;
mod input;
mod ipc;
mod layers;
mod lock;
mod look;
mod monitors;
mod nested;
mod paint;
mod probe;
mod scene;
mod screen;
mod state;
mod windows;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env();
    tracing_subscriber::fmt()
        .with_env_filter(filter.unwrap_or_else(|_| "warn,niwoe_compositor=info".into()))
        .with_writer(std::io::stderr)
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag, script] if flag == "--probe" => probe::run(script),
        programs => nested::run(programs),
    }
}
