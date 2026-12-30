//! Color themes offered in the settings.

use eframe::egui::Color32;

use crate::style::{Colors, rgb};

pub struct Theme {
    pub name: &'static str,
    /// Foreground, background, cursor, selection, sidebar, accent, muted.
    ui: [u32; 7],
    ansi: [u32; 16],
}

impl Theme {
    /// Replaces every color but keeps the opacity.
    pub fn apply(&self, colors: &mut Colors) {
        let [foreground, background, cursor, selection, sidebar, accent, muted] = self.ui.map(rgb);
        let background_opacity = colors.background_opacity;
        let ansi: [Color32; 16] = self.ansi.map(rgb);
        *colors =
            Colors { foreground, background, cursor, selection, background_opacity, sidebar, accent, muted, ansi };
    }

    pub fn colors(&self) -> Colors {
        let mut colors = Colors::default();
        self.apply(&mut colors);
        colors
    }

    pub fn matches(&self, colors: &Colors) -> bool {
        let mut themed = colors.clone();
        self.apply(&mut themed);
        themed == *colors
    }
}

const SOLARIZED: [u32; 16] = [
    0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5, //
    0x002b36, 0xcb4b16, 0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
];

/// The first one is the default.
pub const THEMES: [Theme; 9] = [
    Theme {
        name: "Catppuccin Mocha",
        ui: [0xcdd6f4, 0x1e1e2e, 0xf5e0dc, 0x585b70, 0x181825, 0xfab387, 0x7f849c],
        ansi: [
            0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de, //
            0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
        ],
    },
    Theme {
        name: "Tokyo Night",
        ui: [0xc0caf5, 0x1a1b26, 0xc0caf5, 0x283457, 0x16161e, 0xff9e64, 0x565f89],
        ansi: [
            0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6, //
            0x414868, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5,
        ],
    },
    Theme {
        name: "Dracula",
        ui: [0xf8f8f2, 0x282a36, 0xf8f8f2, 0x44475a, 0x21222c, 0xffb86c, 0x6272a4],
        ansi: [
            0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2, //
            0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
        ],
    },
    Theme {
        name: "Nord",
        ui: [0xd8dee9, 0x2e3440, 0xd8dee9, 0x434c5e, 0x292e39, 0xd08770, 0x7b88a1],
        ansi: [
            0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0, //
            0x4c566a, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
        ],
    },
    Theme {
        name: "Gruvbox Dark",
        ui: [0xebdbb2, 0x282828, 0xebdbb2, 0x504945, 0x1d2021, 0xfe8019, 0x928374],
        ansi: [
            0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984, //
            0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
        ],
    },
    Theme {
        name: "One Dark",
        ui: [0xabb2bf, 0x282c34, 0x528bff, 0x3e4451, 0x21252b, 0xd19a66, 0x7f848e],
        ansi: [
            0x282c34, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf, //
            0x5c6370, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xffffff,
        ],
    },
    Theme {
        name: "Solarized Dark",
        ui: [0x839496, 0x002b36, 0x839496, 0x073642, 0x00212b, 0xcb4b16, 0x586e75],
        ansi: SOLARIZED,
    },
    Theme {
        name: "Solarized Light",
        ui: [0x657b83, 0xfdf6e3, 0x657b83, 0xeee8d5, 0xeee8d5, 0xcb4b16, 0x93a1a1],
        ansi: SOLARIZED,
    },
    Theme {
        name: "Catppuccin Latte",
        ui: [0x4c4f69, 0xeff1f5, 0xdc8a78, 0xacb0be, 0xe6e9ef, 0xfe640b, 0x8c8fa1],
        ansi: [
            0x5c5f77, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xacb0be, //
            0x6c6f85, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xbcc0cc,
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_comes_first() {
        assert_eq!(THEMES[0].colors(), Colors::default());
    }

    #[test]
    fn applying_keeps_opacity() {
        let mut colors = Colors { background_opacity: 0.5, ..Colors::default() };
        THEMES[1].apply(&mut colors);
        assert_eq!(colors.background_opacity, 0.5);
        assert_eq!(THEMES.iter().filter(|t| t.matches(&colors)).map(|t| t.name).collect::<Vec<_>>(), ["Tokyo Night"]);
        colors.accent = Color32::RED;
        assert!(!THEMES.iter().any(|t| t.matches(&colors)));
    }
}
