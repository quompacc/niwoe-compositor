//! Runs in a window on another desktop, to try things without leaving it.

use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::winit::{self, WinitEvent};
use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::calloop::EventLoop;
use smithay::utils::{Rectangle, Transform};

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
    // The window's picture stands on its head
    let turned = Some(Transform::Flipped180);
    output.change_current_state(Some(first), turned, Some(scale), Some((0, 0).into()));
    output.set_preferred(first);
    let mut damage = OutputDamageTracker::from_output(&output);
    let mut state = State::new(&event_loop, Screen::Nested(Box::new(backend)), output)?;
    tracing::info!("programs connect to {}", state.socket);

    event_loop
        .handle()
        .insert_source(events, move |event, _, state| match event {
            WinitEvent::Resized { size, scale_factor } => {
                let scale = Scale::Fractional(scale_factor);
                let output = &state.output;
                output.change_current_state(Some(mode(size)), None, Some(scale), None);
                state.screen_changed();
            }
            WinitEvent::Input(event) => state.input(event),
            WinitEvent::Redraw => {
                if let Err(error) = draw(state, &mut damage) {
                    tracing::error!("no picture: {error}");
                }
            }
            WinitEvent::CloseRequested => state.signal.stop(),
            WinitEvent::Focus(_) => {}
        })?;
    for program in programs {
        state.spawn(program);
    }
    event_loop.run(None, &mut state, |state| {
        if state.dirty
            && let Screen::Nested(backend) = &state.screen
        {
            backend.window().request_redraw();
        }
        state.tidy();
    })?;
    Ok(())
}

fn draw(
    state: &mut State,
    damage: &mut OutputDamageTracker,
) -> Result<(), Box<dyn std::error::Error>> {
    let pieces = state.pieces();
    let ground = state.look.ground();
    let Screen::Nested(backend) = &mut state.screen else {
        return Ok(());
    };
    let size = backend.window_size();
    {
        let (renderer, mut target) = backend.bind()?;
        damage.render_output(renderer, &mut target, 0, &pieces, ground)?;
    }
    backend.submit(Some(&[Rectangle::from_size(size)]))?;
    state.shown();
    Ok(())
}
