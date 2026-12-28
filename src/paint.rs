//! Draws the few symbols of the compositor itself: rounded panels and lines.

use crate::theme::Color;

/// Pictures are drawn at twice their size, so they stay sharp when scaled.
pub const FINE: i32 = 2;

pub struct Canvas {
    pub width: i32,
    pub height: i32,
    /// Premultiplied, red first.
    pixels: Vec<Color>,
}

impl Canvas {
    pub fn new(width: f64, height: f64) -> Self {
        let size = |v: f64| (v * f64::from(FINE)).ceil() as i32;
        let (width, height) = (size(width), size(height));
        Self {
            width,
            height,
            pixels: vec![[0.0; 4]; (width * height) as usize],
        }
    }

    /// Colour every pixel by its distance to a shape, negative inside.
    fn shape(&mut self, color: Color, distance: impl Fn(f32, f32) -> f32) {
        let fine = FINE as f32;
        for y in 0..self.height {
            for x in 0..self.width {
                let at = distance((x as f32 + 0.5) / fine, (y as f32 + 0.5) / fine);
                let cover = (0.5 - at * fine).clamp(0.0, 1.0);
                let pixel = &mut self.pixels[(y * self.width + x) as usize];
                let rest = 1.0 - color[3] * cover;
                for (old, new) in pixel.iter_mut().zip(color) {
                    *old = new * cover + *old * rest;
                }
            }
        }
    }

    pub fn panel(&mut self, [x, y, w, h]: [f32; 4], radius: f32, color: Color) {
        self.shape(color, |px, py| {
            let dx = (px - x - w / 2.0).abs() - w / 2.0 + radius;
            let dy = (py - y - h / 2.0).abs() - h / 2.0 + radius;
            dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
        });
    }

    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let long = (dx * dx + dy * dy).max(1e-6);
        self.shape(color, |px, py| {
            let along = ((px - from.0) * dx + (py - from.1) * dy) / long;
            let along = along.clamp(0.0, 1.0);
            (px - from.0 - along * dx).hypot(py - from.1 - along * dy) - width / 2.0
        });
    }

    /// The outline of a rectangle.
    pub fn frame(&mut self, [x, y, w, h]: [f32; 4], width: f32, color: Color) {
        let (r, b) = (x + w, y + h);
        for (from, to) in [
            ((x, y), (r, y)),
            ((r, y), (r, b)),
            ((r, b), (x, b)),
            ((x, b), (x, y)),
        ] {
            self.line(from, to, width, color);
        }
    }

    /// As the renderer takes it: four bytes, blue first.
    pub fn bytes(&self) -> Vec<u8> {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let four = |[r, g, b, a]: &Color| [byte(*b), byte(*g), byte(*r), byte(*a)];
        self.pixels.iter().flat_map(four).collect()
    }
}
