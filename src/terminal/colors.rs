//! Converts terminal colors to the colors of the current style.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, Rgb};
use eframe::egui::Color32;

use crate::style;

fn palette(i: usize, style: &style::Colors) -> Color32 {
    match i {
        0..16 => style.ansi[i],
        16..232 => {
            let c = |n: usize| if n == 0 { 0 } else { (55 + 40 * n) as u8 };
            let i = i - 16;
            Color32::from_rgb(c(i / 36), c(i / 6 % 6), c(i % 6))
        }
        232..=255 => Color32::from_gray((8 + 10 * (i - 232)) as u8),
        257 | 268 => style.background,
        258 => style.cursor,
        // Dim colors (259..267) are darker versions of the first 8 colors.
        259..=266 => style.ansi[i - 259].lerp_to_gamma(Color32::BLACK, 0.3),
        _ => style.foreground,
    }
}

pub fn indexed(i: usize, colors: &Colors, style: &style::Colors) -> Color32 {
    match colors[i] {
        Some(Rgb { r, g, b }) => Color32::from_rgb(r, g, b),
        None => palette(i, style),
    }
}

pub fn resolve(color: Color, colors: &Colors, style: &style::Colors) -> Color32 {
    match color {
        Color::Spec(Rgb { r, g, b }) => Color32::from_rgb(r, g, b),
        Color::Indexed(i) => indexed(i as usize, colors, style),
        Color::Named(n) => indexed(n as usize, colors, style),
    }
}
