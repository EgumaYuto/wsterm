//! Appearance settings (`~/.config/cabostty/config.toml`).

use std::fs;
use std::io::{self, Write};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use eframe::egui::Color32;
use serde::{Deserialize, Deserializer, de::Error};

use crate::i18n::{Language, t};

/// Template written on first use.
const TEMPLATE: &str = include_str!("config.toml");
pub const FONT_SIZE: RangeInclusive<f32> = 8.0..=32.0;
pub const LINE_HEIGHT: RangeInclusive<f32> = 0.8..=2.0;
pub const PADDING: RangeInclusive<f32> = 0.0..=100.0;
pub const SIDEBAR_WIDTH: RangeInclusive<f32> = 100.0..=600.0;
pub const OPACITY: RangeInclusive<f32> = 0.2..=1.0;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub general: General,
    pub update: Update,
    pub claude: Claude,
    pub font: Font,
    pub layout: Layout,
    pub colors: Colors,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    pub language: Language,
    pub new_tab_directory: NewTabDirectory,
}

/// Where new tabs open unless the user chooses a directory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewTabDirectory {
    /// `~/.cabostty/ws`
    #[default]
    Workspace,
    /// That of the active pane.
    Current,
}

impl NewTabDirectory {
    /// Value in the configuration file.
    fn code(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Current => "current",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Update {
    pub auto: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Claude {
    pub resume: bool,
    /// Show a notification when an agent starts to need an answer.
    pub notify: bool,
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

impl Default for Claude {
    fn default() -> Self {
        Self { resume: true, notify: true }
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

pub fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn parse_color(s: &str) -> Result<Color32, String> {
    s.strip_prefix('#')
        .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .map(rgb)
        .ok_or_else(|| t!("error.color", value = format!("{s:?}")))
}

fn color<'de, D: Deserializer<'de>>(d: D) -> Result<Color32, D::Error> {
    parse_color(&String::deserialize(d)?).map_err(D::Error::custom)
}

fn ansi<'de, D: Deserializer<'de>>(d: D) -> Result<[Color32; 16], D::Error> {
    let list = Vec::<String>::deserialize(d)?;
    let colors = list.iter().map(|s| parse_color(s)).collect::<Result<Vec<_>, _>>().map_err(D::Error::custom)?;
    colors.try_into().map_err(|_| D::Error::custom(t!("error.ansi", count = list.len())))
}

pub fn parse(text: &str) -> Result<Style, String> {
    let style: Style = toml::from_str(text).map_err(|e| e.to_string())?;
    let limits = [
        ("font.size", style.font.size, FONT_SIZE),
        ("font.line_height", style.font.line_height, LINE_HEIGHT),
        ("layout.padding", style.layout.padding, PADDING),
        ("colors.background_opacity", style.colors.background_opacity, OPACITY),
        ("layout.sidebar_width", style.layout.sidebar_width, SIDEBAR_WIDTH),
    ];
    for (name, value, range) in limits {
        // This also rejects NaN.
        if !range.contains(&value) {
            return Err(t!("error.range", name = name, min = range.start(), max = range.end(), value = value));
        }
    }
    Ok(style)
}

fn path_in(home: &Path) -> PathBuf {
    home.join(".config/cabostty/config.toml")
}

/// Contents of the configuration file. Empty (all defaults) if there is none.
pub fn read(home: Option<&Path>) -> io::Result<String> {
    match home.map(path_in).map(fs::read_to_string) {
        Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(e),
        Some(Ok(text)) => Ok(text),
        _ => Ok(String::new()),
    }
}

fn create_if_missing(home: Option<&Path>) -> io::Result<PathBuf> {
    let path = home.map(path_in).ok_or_else(|| io::Error::other(t!("error.no_home")))?;
    fs::create_dir_all(path.parent().unwrap())?;
    match fs::File::create_new(&path) {
        Ok(mut file) => file.write_all(TEMPLATE.as_bytes())?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    Ok(path)
}

/// Opens the configuration file in the default text editor, creating it from the template if needed.
pub fn open_in_editor(home: Option<&Path>) -> io::Result<()> {
    let path = create_if_missing(home)?;
    let status = std::process::Command::new("/usr/bin/open").arg("-t").arg(&path).status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other(t!("error.open_file", path = path.display()))) }
}

/// Saves `style` to the configuration file and returns the new contents.
pub fn write(home: Option<&Path>, style: &Style) -> io::Result<String> {
    let path = create_if_missing(home)?;
    let text = edit(&fs::read_to_string(&path)?, style).map_err(io::Error::other)?;
    // Write in place instead of renaming, because the file may be a symlink into a dotfiles repository.
    fs::write(&path, &text)?;
    Ok(text)
}

/// Changes only the values that differ from `text`, keeping comments and layout.
fn edit(text: &str, style: &Style) -> Result<String, String> {
    use toml_edit::{Array, DocumentMut, Item, Table, Value};
    // Going through the shortest decimal keeps 0.9 from becoming 0.8999999761581421.
    let num = |v: f32| Value::from(v.to_string().parse::<f64>().unwrap_or_default());
    let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    let values = |s: &Style| {
        let c = &s.colors;
        [
            ("general", "language", Value::from(s.general.language.code())),
            ("general", "new_tab_directory", Value::from(s.general.new_tab_directory.code())),
            ("update", "auto", Value::from(s.update.auto)),
            ("claude", "resume", Value::from(s.claude.resume)),
            ("claude", "notify", Value::from(s.claude.notify)),
            ("font", "family", Value::from(s.font.family.as_str())),
            ("font", "size", num(s.font.size)),
            ("font", "line_height", num(s.font.line_height)),
            ("layout", "padding", num(s.layout.padding)),
            ("layout", "sidebar_width", num(s.layout.sidebar_width)),
            ("colors", "foreground", hex(c.foreground).into()),
            ("colors", "background", hex(c.background).into()),
            ("colors", "cursor", hex(c.cursor).into()),
            ("colors", "selection", hex(c.selection).into()),
            ("colors", "background_opacity", num(c.background_opacity)),
            ("colors", "sidebar", hex(c.sidebar).into()),
            ("colors", "accent", hex(c.accent).into()),
            ("colors", "muted", hex(c.muted).into()),
            ("colors", "ansi", Value::from(c.ansi.iter().map(|&c| hex(c)).collect::<Array>())),
        ]
    };
    let current = parse(text)?;
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    for ((section, key, new), (_, _, old)) in values(style).into_iter().zip(values(&current)) {
        if new.to_string() == old.to_string() {
            continue;
        }
        let table = doc.entry(section).or_insert_with(|| Item::Table(Table::new()));
        let table = table.as_table_like_mut().ok_or_else(|| format!("{section} is not a table"))?;
        match table.get_mut(key).and_then(Item::as_value_mut) {
            Some(value) => {
                let decor = value.decor().clone();
                *value = new;
                *value.decor_mut() = decor;
            }
            None => drop(table.insert(key, Item::Value(new))),
        }
    }
    let text = doc.to_string();
    if parse(&text)? != *style {
        return Err("the edited file does not match the settings".into());
    }
    Ok(text)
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
        assert_eq!(count(&all.join("\n").parse().unwrap()), 19);
    }

    #[test]
    fn edits_keep_comments() {
        let mut style = Style::default();
        assert_eq!(edit(TEMPLATE, &style).unwrap(), TEMPLATE);
        style.font.size = 14.5;
        style.colors.background_opacity = 0.85;
        style.colors.ansi[1] = Color32::RED;
        style.update.auto = false;
        style.general.language = Language::Ja;
        style.general.new_tab_directory = NewTabDirectory::Current;
        style.claude.resume = false;
        style.claude.notify = false;
        let text = edit(TEMPLATE, &style).unwrap();
        assert!(text.contains("background_opacity = 0.85\n"), "{text}");
        assert!(TEMPLATE.lines().all(|l| text.lines().any(|t| t == l)), "{text}");

        // Values already in the file change in place, and go back to the default the same way.
        let text = "# mine\n[font]\n# big\nsize = 20 # px\n";
        assert_eq!(edit(text, &Style::default()).unwrap(), "# mine\n[font]\n# big\nsize = 13.0 # px\n");
        // Works with an empty file and with inline tables; refuses files with mistakes.
        assert_eq!(parse(&edit("", &style).unwrap()).unwrap(), style);
        assert_eq!(parse(&edit("font = { size = 9 }", &style).unwrap()).unwrap(), style);
        assert!(edit("[font]\nsiez = 1", &style).is_err());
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
            "[general]\nnew_tab_directory = \"elsewhere\"",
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
