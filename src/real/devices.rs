//! Mouse, touchpad and keyboard as the user set them.

use smithay::input::keyboard::LedState;
use smithay::reexports::input::{Device, DeviceCapability};

use crate::look::Pointing;
use crate::state::State;

impl State {
    pub(super) fn add_device(&mut self, mut device: Device) {
        settle(&mut device, &self.look.pointing);
        let lights = self.seat.get_keyboard().map(|k| k.led_state());
        if let Some(lights) = lights {
            device.led_update(lights.into());
        }
        if let Some(real) = self.real() {
            real.devices.push(device);
        }
    }

    pub(super) fn remove_device(&mut self, device: &Device) {
        if let Some(real) = self.real() {
            real.devices.retain(|d| d != device);
        }
    }

    /// The settings changed.
    pub fn settle_devices(&mut self) {
        let wanted = self.look.pointing.clone();
        if let Some(real) = self.real() {
            for device in &mut real.devices {
                settle(device, &wanted);
            }
        }
    }

    /// The number pad types numbers from the start.
    pub(super) fn light_numbers(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let mut keys = keyboard.modifier_state();
        keys.num_lock = true;
        keyboard.set_modifier_state(keys);
        self.show_lights(keyboard.led_state());
    }

    /// Caps Lock and its like on every keyboard.
    pub fn show_lights(&mut self, lights: LedState) {
        if let Some(real) = self.real() {
            let keyboards = real.devices.iter_mut();
            for device in keyboards.filter(|d| d.has_capability(DeviceCapability::Keyboard)) {
                device.led_update(lights.into());
            }
        }
    }
}

/// What the user did not choose stays as the device has it. A device that
/// cannot do something says so, which is no error.
fn settle(device: &mut Device, wanted: &Pointing) {
    let touchpad = device.config_tap_finger_count() > 0;
    let speed = if touchpad {
        wanted.touchpad_speed
    } else {
        wanted.mouse_speed
    };
    if device.config_accel_is_available() {
        let speed = speed.unwrap_or_else(|| device.config_accel_default_speed());
        let _ = device.config_accel_set_speed(speed.clamp(-1.0, 1.0));
    }
    if touchpad {
        let tap = wanted.tap;
        let tap = tap.unwrap_or_else(|| device.config_tap_default_enabled());
        let _ = device.config_tap_set_enabled(tap);
        let natural = wanted.natural_scroll;
        let natural =
            natural.unwrap_or_else(|| device.config_scroll_default_natural_scroll_enabled());
        let _ = device.config_scroll_set_natural_scroll_enabled(natural);
    }
}
