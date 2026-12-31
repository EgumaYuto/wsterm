//! Colors of the sidebar, the settings and other egui widgets, from the configured ones.

use eframe::egui::{self, Theme, Visuals};

use crate::style::Colors;

pub fn visuals(c: &Colors) -> (Theme, Visuals) {
    let light = c.sidebar.intensity() > 0.5;
    let (theme, mut visuals) = if light { (Theme::Light, Visuals::light()) } else { (Theme::Dark, Visuals::dark()) };
    visuals.window_fill = c.sidebar;
    // Derive buttons, sliders and borders from the theme instead of egui's grays.
    let tint = |t| c.sidebar.lerp_to_gamma(c.foreground, t);
    visuals.extreme_bg_color = tint(0.06);
    visuals.window_stroke.color = tint(0.2);
    let w = &mut visuals.widgets;
    w.noninteractive.bg_stroke.color = tint(0.12);
    for (state, fill) in [(&mut w.inactive, 0.12), (&mut w.hovered, 0.2), (&mut w.active, 0.28), (&mut w.open, 0.16)] {
        state.bg_fill = tint(fill);
        state.weak_bg_fill = tint(fill);
        state.bg_stroke = egui::Stroke::NONE;
        state.fg_stroke.color = c.foreground;
        state.corner_radius = egui::CornerRadius::same(6);
    }
    visuals.panel_fill = c.sidebar.gamma_multiply(c.background_opacity);
    visuals.override_text_color = Some(c.foreground);
    visuals.selection.bg_fill = c.selection;
    visuals.selection.stroke.color = c.foreground;
    (theme, visuals)
}
