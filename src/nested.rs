//! Runs in a window on another desktop, to try things without leaving it.

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture, ffi};
use smithay::backend::renderer::{Bind, Frame, Offscreen, Renderer, Texture};
use smithay::backend::winit::{self, WinitEvent};
use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::calloop::EventLoop;
use smithay::utils::{Buffer, Rectangle, Size, Transform};

use crate::state::{Screen, State};

pub fn output(name: &str) -> Output {
    let about = PhysicalProperties {
        size: (0, 0).into(),
        subpixel: Subpixel::Unknown,
        make: "NIWOE".into(),
        model: name.into(),
        serial_number: String::new(),
    };
    Output::new(name.into(), about)
}

pub fn run(programs: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop: EventLoop<State> = EventLoop::try_new()?;
    let (backend, events) = winit::init::<GlesRenderer>()?;
    backend.window().set_title("NIWOE Desktop (Probe)");
    let mode = |size| Mode {
        size,
        refresh: 60_000,
    };
    let output = output("nested");
    let first = mode(backend.window_size());
    let scale = Scale::Fractional(backend.scale_factor());
    output.change_current_state(Some(first), None, Some(scale), Some((0, 0).into()));
    output.set_preferred(first);
    let mut canvas = Canvas {
        damage: OutputDamageTracker::from_output(&output),
        texture: None,
    };
    let mut state = State::new(&event_loop, Screen::Nested(Box::new(backend)))?;
    state.add_monitor(output);
    tracing::info!("programs connect to {}", state.socket);

    event_loop
        .handle()
        .insert_source(events, move |event, _, state| match event {
            WinitEvent::Resized { size, .. } => {
                let output = state.output(0);
                if let Some(before) = output.current_mode() {
                    output.delete_mode(before);
                }
                output.change_current_state(Some(mode(size)), None, None, None);
                state.use_kept_screens();
            }
            WinitEvent::Input(event) => state.input(event),
            WinitEvent::Redraw => {
                if let Err(error) = canvas.draw(state) {
                    tracing::error!("no picture: {error}");
                    // Again with the next change, not at once and for ever
                    state.monitors[0].redraw = false;
                }
            }
            WinitEvent::CloseRequested => state.signal.stop(),
            WinitEvent::Focus(_) => {}
        })?;
    for program in programs {
        state.spawn(program);
    }
    event_loop.run(None, &mut state, |state| {
        state.spread_dirt();
        if state.monitors[0].redraw
            && let Screen::Nested(backend) = &state.screen
        {
            backend.window().request_redraw();
        }
        state.tidy();
    })?;
    Ok(())
}

/// The picture is made aside and drawn into the window in one go: the glass
/// uses other surfaces in between, and the window would lose its place.
struct Canvas {
    damage: OutputDamageTracker,
    texture: Option<GlesTexture>,
}

impl Canvas {
    fn draw(&mut self, state: &mut State) -> Result<(), Box<dyn std::error::Error>> {
        let pieces = state.pieces(0);
        let ground = state.ground();
        let Screen::Nested(backend) = &mut state.screen else {
            return Ok(());
        };
        let size = backend.window_size();
        let all = Rectangle::from_size(size);
        let renderer = backend.renderer();
        let pixels = Size::<i32, Buffer>::from((size.w, size.h));
        let texture = match self.texture.take().filter(|t| t.size() == pixels) {
            Some(texture) => texture,
            None => renderer.create_buffer(Fourcc::Abgr8888, pixels)?,
        };
        let made = self.texture.insert(texture);
        let mut target = renderer.bind(made)?;
        let damage = &mut self.damage;
        damage.render_output(renderer, &mut target, 0, &pieces, ground)?;
        drop(target);
        {
            let (renderer, mut window) = backend.bind()?;
            // The window's picture stands on its head
            let mut frame = renderer.render(&mut window, size, Transform::Flipped180)?;
            // Without a window some drivers (NVIDIA) switch drawing to it off,
            // and do not switch it on again with the next one
            // SAFETY: the array lives as long as the call
            frame.with_context(|gl| unsafe { gl.DrawBuffers(1, [ffi::BACK].as_ptr()) })?;
            let (whole, turn) = (Rectangle::from_size(pixels.to_f64()), Transform::Normal);
            frame.render_texture_from_to(made, whole, all, &[all], &[all], turn, 1.0, None, &[])?;
            // Swapping the buffers waits for it
            let _ = frame.finish()?;
        }
        backend.submit(Some(&[all]))?;
        state.shown(0);
        state.lock_shown(0);
        Ok(())
    }
}
