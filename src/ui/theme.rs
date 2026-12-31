//! Colors of the sidebar, the settings and other egui widgets, from the configured ones.

use eframe::egui::{self, Color32, Rgba, Theme, Visuals};

use crate::style::Colors;

/// Contrast with the sidebar color below which the configured selection is too hard to see on it.
/// All themes but Solarized Light are above.
const MIN_SELECTION: f32 = 1.25;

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
    // Marks the selected page of the settings, items of lists, and text in fields. The terminal uses `c.selection` itself.
    visuals.selection.bg_fill = if contrast(c.selection, c.sidebar) < MIN_SELECTION { tint(0.25) } else { c.selection };
    visuals.selection.stroke.color = c.foreground;
    (theme, visuals)
}

/// Black or white, whichever is easier to read on `fill`.
pub fn text_on(fill: Color32) -> Color32 {
    if contrast(Color32::BLACK, fill) > contrast(Color32::WHITE, fill) { Color32::BLACK } else { Color32::WHITE }
}

/// Contrast ratio of two opaque colors as defined by WCAG, from 1 to 21.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let luminance = |color| {
        let c = Rgba::from(color);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::THEMES;

    #[test]
    fn text_is_readable_on_the_accent_of_all_themes() {
        for theme in &THEMES {
            let accent = theme.colors().accent;
            let ratio = contrast(text_on(accent), accent);
            // The minimum that WCAG asks for small text.
            assert!(ratio >= 4.5, "{}: {ratio}", theme.name);
        }
    }

    #[test]
    fn selection_changes_only_where_it_is_hard_to_see() {
        let fill = |colors: &Colors| visuals(colors).1.selection.bg_fill;
        for theme in &THEMES {
            let colors = theme.colors();
            assert_eq!(fill(&colors) == colors.selection, theme.name != "Solarized Light", "{}", theme.name);
        }
    }

    #[test]
    fn selection_stands_out_in_text_fields() {
        for theme in &THEMES {
            let colors = theme.colors();
            // The configured one, and custom ones that match the window or a field.
            let field = visuals(&colors).1.extreme_bg_color;
            for selection in [colors.selection, colors.sidebar, field] {
                let (_, visuals) = visuals(&Colors { selection, ..colors.clone() });
                let ratio = contrast(visuals.selection.bg_fill, visuals.extreme_bg_color);
                assert!(ratio >= 1.15, "{} with {selection:?}: {ratio}", theme.name);
            }
        }
    }
}
