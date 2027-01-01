//! The icons of the main window, from [Lucide](https://lucide.dev).
//!
//! They are glyphs of `assets/icons.ttf`, which `scripts/icons.py` makes. To add one, add its name there, run the
//! script, and add the code point it prints here.

use eframe::egui::{Align2, Color32, FontData, FontFamily, FontId, Painter, Pos2, Response, Ui};

use crate::style::Colors;

/// Font family with only the icons.
pub const FAMILY: &str = "icons";
/// Width and height in points, with the empty space around the lines. The lines are 1/12 of it wide.
const SIZE: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    ChevronDown,
    ChevronRight,
    Close,
    Folder,
    FolderOpen,
    FolderPlus,
    /// Two stacked sheets.
    Layers,
    Plus,
    /// A prompt.
    Prompt,
    /// A window with a prompt.
    Terminal,
}

impl Icon {
    pub const fn glyph(self) -> char {
        match self {
            Self::ChevronDown => '\u{e06d}',
            Self::ChevronRight => '\u{e06f}',
            Self::Close => '\u{e1b2}',
            Self::Folder => '\u{e0d7}',
            Self::FolderOpen => '\u{e247}',
            Self::FolderPlus => '\u{e0d9}',
            Self::Layers => '\u{e52a}',
            Self::Plus => '\u{e13d}',
            Self::Prompt => '\u{e181}',
            Self::Terminal => '\u{e20a}',
        }
    }

    /// Points right while something is collapsed, and down while it shows.
    pub const fn disclosure(collapsed: bool) -> Self {
        if collapsed { Self::ChevronRight } else { Self::ChevronDown }
    }

    pub fn paint(self, painter: &Painter, center: Pos2, color: Color32) {
        let font = FontId::new(SIZE, FontFamily::Name(FAMILY.into()));
        painter.text(center, Align2::CENTER_CENTER, self.glyph(), font, color);
    }

    /// Paints it as a button, which is muted, and brighter under the pointer. It has the accent color while it is
    /// `armed`: it waits for a second click.
    pub fn paint_button(self, ui: &Ui, button: &Response, armed: bool, colors: &Colors) {
        let hovered = button.hovered();
        if hovered {
            ui.painter().rect_filled(button.rect, 4.0, colors.foreground.gamma_multiply(0.15));
        }
        let color = match (armed, hovered) {
            (true, _) => colors.accent,
            (false, true) => colors.foreground,
            (false, false) => colors.muted,
        };
        self.paint(ui.painter(), button.rect.center(), color);
    }
}

/// The font for `FAMILY`.
pub fn font() -> FontData {
    let mut font = FontData::from_static(include_bytes!("../../assets/icons.ttf"));
    // Moves straight lines to whole pixels, which keeps them sharp without Retina.
    font.tweak.hinting = Some(true);
    font
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::fonts::install_fonts;
    use eframe::egui::{Context, RawInput};

    #[test]
    fn the_font_has_only_the_icons_in_use() {
        use Icon::*;
        let all = [ChevronDown, ChevronRight, Close, Folder, FolderOpen, FolderPlus, Layers, Plus, Prompt, Terminal];
        let ctx = Context::default();
        install_fonts(&ctx, "Menlo").unwrap();
        ctx.run_ui(RawInput::default(), |_| {}).textures_delta.clear();
        let font = FontId::new(SIZE, FontFamily::Name(FAMILY.into()));
        let in_font: Vec<char> =
            ctx.fonts_mut(|fonts| ('\u{e000}'..='\u{f8ff}').filter(|&c| fonts.has_glyph(&font, c)).collect());
        let mut used = all.map(Icon::glyph);
        used.sort_unstable();
        assert_eq!(in_font, used);
    }
}
