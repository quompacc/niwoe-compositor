//! Colours of the NIWOE design, as in `niwoe-tokens` of the shell. Until
//! the compositor lives beside the shell they are kept here.

pub type Color = [f32; 4];

const fn rgb(hex: u32, alpha: f32) -> Color {
    let [_, r, g, b] = hex.to_be_bytes();
    // Premultiplied, as the renderer takes it
    let part = alpha / 255.0;
    [r as f32 * part, g as f32 * part, b as f32 * part, alpha]
}

pub const GROUND: Color = rgb(0x0b_0f_17, 1.0);
pub const ACTIVE: Color = rgb(0x6e_a8_ff, 1.0);
pub const INACTIVE: Color = rgb(0x2a_34_47, 1.0);
pub const PANEL: Color = rgb(0x12_19_27, 0.96);
pub const HOVER: Color = rgb(0x6e_a8_ff, 0.22);
pub const TEXT: Color = rgb(0xe6_ec_f5, 1.0);
/// Where a held window would go.
pub const PLACE: Color = rgb(0x6e_a8_ff, 0.24);
