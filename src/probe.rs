//! Runs without any screen and follows a script: for tests with real
//! programs that touch neither the desktop nor its input.
//!
//! One command per line: `spawn PROGRAM`, `wait MS`, `move X Y`,
//! `press`/`release` (`right`, `back`), `wheel STEPS`, `super on|off`,
//! `key CODE`, `shot FILE [SCREEN]`, `list`, `scale N`, `plug NAME WxH`,
//! `unplug NAME`. Coordinates are logical pixels of the unturned screen,
//! codes those of the kernel.

use std::time::{Duration, Instant};

use smithay::backend::allocator::Fourcc;
use smithay::backend::egl::{EGLContext, EGLDevice, EGLDisplay};
use smithay::backend::input::{Axis, AxisSource, ButtonState, InputTime, KeyState};
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::{Bind, ExportMem, Offscreen};
use smithay::input::pointer::AxisFrame;
use smithay::output::{Mode, Output, Scale};
use smithay::reexports::calloop::EventLoop;
use smithay::utils::{Rectangle, Transform};

use crate::input::{LEFT, RIGHT};
use crate::state::{Screen, State};

type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

const SIZE: (i32, i32) = (1600, 900);
const SUPER: u32 = 125;
/// The mouse's own button for going back.
const BACK: u32 = 0x113;

fn renderer() -> Fallible<GlesRenderer> {
    let device = EGLDevice::enumerate()?.next().ok_or("no graphics device")?;
    // SAFETY: display and context are used on this thread only
    unsafe {
        let display = EGLDisplay::new(device)?;
        Ok(GlesRenderer::new(EGLContext::new(&display)?)?)
    }
}

pub fn run(script: &str) -> Fallible {
    let mut event_loop: EventLoop<State> = EventLoop::try_new()?;
    let mut state = State::new(&event_loop, Screen::Hidden(Box::new(renderer()?)))?;
    state.add_monitor(screen("probe", SIZE));
    let text = std::fs::read_to_string(script)?;
    for line in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        step(&mut state, word, rest)?;
        let wait = if word == "wait" { rest.parse()? } else { 20 };
        let end = Instant::now() + Duration::from_millis(wait);
        while Instant::now() < end {
            event_loop.dispatch(Some(Duration::from_millis(5)), &mut state)?;
            state.spread_dirt();
            for at in 0..state.monitors.len() {
                if state.monitors[at].redraw {
                    draw(&mut state, at, None)?;
                }
            }
            state.tidy();
        }
    }
    for known in state.windows.values() {
        known.toplevel().send_close();
    }
    state.tidy();
    Ok(())
}

fn screen(name: &str, size: (i32, i32)) -> Output {
    let output = crate::nested::output(name);
    let mode = Mode {
        size: size.into(),
        refresh: 60_000,
    };
    let scale = Some(Scale::Integer(1));
    output.change_current_state(Some(mode), Some(Transform::Normal), scale, None);
    output
}

fn step(state: &mut State, word: &str, rest: &str) -> Fallible {
    let now = InputTime::now();
    if matches!(
        word,
        "move" | "press" | "release" | "wheel" | "super" | "key"
    ) {
        state.touched();
    }
    let button = match rest {
        "right" => RIGHT,
        "back" => BACK,
        _ => LEFT,
    };
    match word {
        "wait" => {}
        "spawn" => state.spawn(rest),
        "move" => {
            let (x, y) = rest.split_once(' ').ok_or("move X Y")?;
            let at = (x.parse()?, y.parse()?).into();
            state.pointer_to(state.turned(at), now);
        }
        "press" => state.button(button, ButtonState::Pressed, now),
        "release" => state.button(button, ButtonState::Released, now),
        // Steps of a wheel, down when more than none
        "wheel" => {
            let steps: i32 = rest.parse()?;
            let frame = AxisFrame::new(now)
                .source(AxisSource::Wheel)
                .value(Axis::Vertical, f64::from(steps) * 15.0)
                .v120(Axis::Vertical, steps * 120);
            let pointer = state.seat.get_pointer().ok_or("no pointer")?;
            pointer.axis(state, frame);
            pointer.frame(state);
        }
        "super" if rest == "on" => state.key((SUPER + 8).into(), KeyState::Pressed, now),
        "super" => state.key((SUPER + 8).into(), KeyState::Released, now),
        "key" => {
            let code: u32 = rest.parse()?;
            state.key((code + 8).into(), KeyState::Pressed, now);
            state.key((code + 8).into(), KeyState::Released, now);
        }
        "scale" => {
            let scale = Some(Scale::Fractional(rest.parse()?));
            state
                .output(0)
                .change_current_state(None, None, scale, None);
            state.lay_out_screens();
        }
        "plug" => {
            let (name, size) = rest.split_once(' ').ok_or("plug NAME WxH")?;
            let (w, h) = size.split_once('x').ok_or("plug NAME WxH")?;
            state.add_monitor(screen(name, (w.parse()?, h.parse()?)));
        }
        "unplug" => {
            let at = state.monitor_named(rest).ok_or("no such screen")?;
            let output = state.output(at).clone();
            state.remove_monitor(&output);
        }
        "shot" => {
            let (file, name) = rest.split_once(' ').unwrap_or((rest, ""));
            draw(state, state.monitor_named(name).unwrap_or(0), Some(file))?;
        }
        "list" => {
            println!("{rest} pointer {:?}", state.cursor);
            for win in state.desk.shown() {
                let r = state.desk.rect(win);
                let known = state.windows.get(&win.id);
                let real = known.map(|k| k.window.geometry().size);
                let real = real.map_or((0, 0), |s| (s.w, s.h));
                println!("{rest} {} {:?} {:?} drawn {real:?}", win.id, win.mode, r);
            }
        }
        other => return Err(format!("unknown command {other}").into()),
    }
    Ok(())
}

fn draw(state: &mut State, at: usize, file: Option<&str>) -> Fallible {
    let pieces = state.pieces(at);
    let mut damage = OutputDamageTracker::from_output(state.output(at));
    let mode = state.output(at).current_mode().ok_or("no mode")?;
    let (w, h) = (mode.size.w, mode.size.h);
    let ground = state.ground();
    let renderer = state.screen.renderer();
    let mut texture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, (w, h).into())?;
    let mut target = renderer.bind(&mut texture)?;
    damage.render_output(renderer, &mut target, 0, &pieces, ground)?;
    if let Some(file) = file {
        let all = Rectangle::from_size((w, h).into());
        let copy = renderer.copy_framebuffer(&target, all, Fourcc::Abgr8888)?;
        let bytes = renderer.map_texture(&copy)?;
        let mut out = format!("P6 {w} {h} 255\n").into_bytes();
        out.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]]),
        );
        std::fs::write(file, out)?;
    }
    drop(target);
    state.shown(at);
    state.lock_shown(at);
    Ok(())
}
