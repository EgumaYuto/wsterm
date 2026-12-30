//! Appearance settings (`~/.config/wsterm/config.toml`).

use std::fs;
use std::io::{self, Write};
use std::ops::RangeInclusive;
use std::path::PathBuf;

use eframe::egui::Color32;
use serde::{Deserialize, Deserializer, de::Error};

/// Template written on first use.
const TEMPLATE: &str = include_str!("config.toml");
pub const FONT_SIZE: RangeInclusive<f32> = 8.0..=32.0;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub update: Update,
    pub font: Font,
    pub layout: Layout,
    pub colors: Colors,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Update {
    pub auto: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Font {
    pub family: String,
    pub size: f32,
    pub line_height: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
    pub padding: f32,
    pub sidebar_width: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Colors {
    #[serde(deserialize_with = "color")]
    pub foreground: Color32,
    #[serde(deserialize_with = "color")]
    pub background: Color32,
    /// Opacity of the background and the sidebar.
    pub background_opacity: f32,
    #[serde(deserialize_with = "color")]
    pub cursor: Color32,
    #[serde(deserialize_with = "color")]
    pub selection: Color32,
    #[serde(deserialize_with = "color")]
    pub sidebar: Color32,
    #[serde(deserialize_with = "color")]
    pub accent: Color32,
    #[serde(deserialize_with = "color")]
    pub muted: Color32,
    #[serde(deserialize_with = "ansi")]
    pub ansi: [Color32; 16],
}

impl Default for Update {
    fn default() -> Self {
        Self { auto: true }
    }
}

impl Default for Font {
    fn default() -> Self {
        Self { family: "Menlo".into(), size: 13.0, line_height: 1.0 }
    }
}

impl Default for Layout {
    fn default() -> Self {
        Self { padding: 6.0, sidebar_width: 220.0 }
    }
}

/// Catppuccin Mocha.
impl Default for Colors {
    fn default() -> Self {
        Self {
            foreground: rgb(0xcdd6f4),
            background: rgb(0x1e1e2e),
            background_opacity: 0.9,
            cursor: rgb(0xf5e0dc),
            selection: rgb(0x585b70),
            sidebar: rgb(0x181825),
            accent: rgb(0xfab387),
            muted: rgb(0x7f849c),
            ansi: [
                0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de, //
                0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
            ]
            .map(rgb),
        }
    }
}

fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn parse_color(s: &str) -> Result<Color32, String> {
    s.strip_prefix('#')
        .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .map(rgb)
        .ok_or_else(|| format!("色は \"#rrggbb\" で指定してください: {s:?}"))
}

fn color<'de, D: Deserializer<'de>>(d: D) -> Result<Color32, D::Error> {
    parse_color(&String::deserialize(d)?).map_err(D::Error::custom)
}

fn ansi<'de, D: Deserializer<'de>>(d: D) -> Result<[Color32; 16], D::Error> {
    let list = Vec::<String>::deserialize(d)?;
    let colors = list.iter().map(|s| parse_color(s)).collect::<Result<Vec<_>, _>>().map_err(D::Error::custom)?;
    colors.try_into().map_err(|_| D::Error::custom(format!("ansi は 16 色必要です ({} 色)", list.len())))
}

pub fn parse(text: &str) -> Result<Style, String> {
    let style: Style = toml::from_str(text).map_err(|e| e.to_string())?;
    let limits = [
        ("font.size", style.font.size, FONT_SIZE),
        ("font.line_height", style.font.line_height, 0.8..=2.0),
        ("layout.padding", style.layout.padding, 0.0..=100.0),
        ("colors.background_opacity", style.colors.background_opacity, 0.2..=1.0),
        ("layout.sidebar_width", style.layout.sidebar_width, 100.0..=600.0),
    ];
    for (name, value, range) in limits {
        // This also rejects NaN.
        if !range.contains(&value) {
            return Err(format!("{name} は {} から {} の間にしてください: {value}", range.start(), range.end()));
        }
    }
    Ok(style)
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".config/wsterm/config.toml"))
}

/// Contents of the configuration file. Empty (all defaults) if there is none.
pub fn read() -> io::Result<String> {
    match path().map(fs::read_to_string) {
        Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(e),
        Some(Ok(text)) => Ok(text),
        _ => Ok(String::new()),
    }
}

/// Opens the configuration file in the default text editor, creating it from the template if needed.
pub fn open_in_editor() -> io::Result<()> {
    let path = path().ok_or_else(|| io::Error::other("HOME が設定されていません"))?;
    fs::create_dir_all(path.parent().unwrap())?;
    match fs::File::create_new(&path) {
        Ok(mut file) => file.write_all(TEMPLATE.as_bytes())?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let status = std::process::Command::new("/usr/bin/open").arg("-t").arg(&path).status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other(format!("{} を開けません", path.display()))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The values shown in the template must match the actual defaults.
    #[test]
    fn template_matches_defaults() {
        assert_eq!(parse(TEMPLATE).unwrap(), Style::default());
        let is_setting = |l: &str| l.starts_with('#') && !l.starts_with("# ");
        let all: Vec<_> = TEMPLATE.lines().map(|l| if is_setting(l) { &l[1..] } else { l }).collect();
        assert_eq!(parse(&all.join("\n")).unwrap(), Style::default());
        let count = |t: &toml::Table| t.values().map(|v| v.as_table().unwrap().len()).sum::<usize>();
        assert_eq!(count(&all.join("\n").parse().unwrap()), 15);
    }

    #[test]
    fn partial_override() {
        let s = parse("[colors]\nbackground = \"#FFffff\"\n[font]\nsize = 16").unwrap();
        assert_eq!((s.colors.background, s.font.size), (Color32::WHITE, 16.0));
        assert_eq!(s.colors.foreground, Colors::default().foreground);
    }

    #[test]
    fn rejects_mistakes() {
        for bad in [
            "[font]\nsize = 0",
            "[font]\nsize = nan",
            "[font]\nsiez = 12",
            "[colors]\nbackground_opacity = 0",
            "[colors]\naccent = \"red\"",
            "[colors]\naccent = \"#あい\"",
            "[colors]\nansi = [\"#000000\"]",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
