//! The "super greenish" palette. Every colour lives here so the whole app can be
//! re-skinned from one place.

use ratatui::style::Color;

pub const BG: Color = Color::Rgb(5, 14, 10);
pub const PANEL: Color = Color::Rgb(9, 24, 16);
pub const PANEL_HI: Color = Color::Rgb(13, 34, 23);
pub const BORDER: Color = Color::Rgb(24, 62, 42);
pub const BORDER_HI: Color = Color::Rgb(40, 104, 68);

pub const FG: Color = Color::Rgb(214, 245, 226);
pub const MUTED: Color = Color::Rgb(92, 134, 108);
pub const FAINT: Color = Color::Rgb(46, 78, 60);

pub const GREEN: Color = Color::Rgb(29, 185, 84);
pub const GREEN_BRIGHT: Color = Color::Rgb(60, 240, 130);
pub const GREEN_SOFT: Color = Color::Rgb(23, 130, 62);
pub const DEEP: Color = Color::Rgb(6, 40, 24);

pub const ERROR: Color = Color::Rgb(255, 110, 110);

/// Linear blend between two RGB colours (`t` in 0.0..=1.0).
pub fn lerp(a: (u8, u8, u8), b: (u8, u8, u8), t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    Color::Rgb(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

pub const GRAD_LO: (u8, u8, u8) = (12, 92, 46);
pub const GRAD_HI: (u8, u8, u8) = (90, 255, 160);
pub const GRAD_TOP: (u8, u8, u8) = (200, 255, 210);

/// The signature green gradient used by progress bars and equaliser bars.
pub fn ramp(t: f64) -> Color {
    if t < 0.5 {
        lerp(GRAD_LO, GRAD_HI, t * 2.0)
    } else {
        lerp(GRAD_HI, GRAD_TOP, (t - 0.5) * 2.0)
    }
}
