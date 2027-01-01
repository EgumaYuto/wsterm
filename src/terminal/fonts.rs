//! Loads the fonts: the configured one for the main window, a fixed one for the settings window, and the icons.

use std::sync::Arc;

use eframe::egui::{self, FontFamily};

use crate::i18n::t;
use crate::ui::icons;

/// Font family for bold text in the main window. The regular one is `FontFamily::Monospace`.
pub const BOLD: &str = "bold";
/// Font family for bold text in the settings window. The regular one is `FontFamily::Proportional`.
pub const SETTINGS_BOLD: &str = "settings-bold";

/// Uses the configured font for all text, including popups. Keeps the sizes.
pub fn use_configured_font(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| style.text_styles.values_mut().for_each(|font| font.family = FontFamily::Monospace));
}

/// Runs `show` with the font of the settings window, which does not depend on the configuration.
/// Popups take their style from the context, so changing only that of the `Ui` would miss them.
pub fn with_settings_font<R>(ctx: &egui::Context, show: impl FnOnce() -> R) -> R {
    let style = ctx.global_style();
    ctx.global_style_mut(|style| style.text_styles = egui::style::default_text_styles());
    let result = show();
    ctx.set_global_style(style);
    result
}

/// Loads fonts. If `family` is not installed, uses Menlo and returns an error.
pub fn install_fonts(ctx: &egui::Context, family: &str) -> Result<(), String> {
    let mut fonts = egui::FontDefinitions::default();
    // On their own, so that no other font changes them.
    fonts.font_data.insert(icons::FAMILY.to_owned(), Arc::new(icons::font()));
    fonts.families.insert(FontFamily::Name(icons::FAMILY.into()), vec![icons::FAMILY.to_owned()]);
    let bold = FontFamily::Name(BOLD.into());
    let mut mono = fonts.families[&FontFamily::Monospace].clone();
    let mut bold_list = mono.clone();
    let mut add = |name: &str, bytes: Option<Vec<u8>>, index: u32| {
        let mut data = egui::FontData::from_owned(bytes?);
        data.index = index;
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        Some(name.to_owned())
    };
    let mut load = |name: &str, path: &str, index: u32| add(name, std::fs::read(path).ok(), index);
    let menlo = load("menlo", "/System/Library/Fonts/Menlo.ttc", 0);
    let menlo_bold = load("menlo-bold", "/System/Library/Fonts/Menlo.ttc", 1);
    let kanji = load("hiragino", "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc", 0);
    let kanji_bold = load("hiragino-bold", "/System/Library/Fonts/ヒラギノ角ゴシック W6.ttc", 0);
    let symbols = load("symbols", "/System/Library/Fonts/Apple Symbols.ttf", 0);

    let (mut custom, mut custom_bold) = (None, None);
    if family != "Menlo" {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let mut find = |name: &str, weight| {
            let families = &[fontdb::Family::Name(family)];
            let id = db.query(&fontdb::Query { families, weight, ..Default::default() })?;
            let (bytes, index) = db.with_face_data(id, |data, index| (data.to_vec(), index))?;
            add(name, Some(bytes), index)
        };
        custom = find("custom", fontdb::Weight::NORMAL);
        custom_bold = find("custom-bold", fontdb::Weight::BOLD);
    }
    let found = family == "Menlo" || custom.is_some();

    // egui's own UI font has no bold weight. Hiragino covers both Latin and Japanese.
    let mut settings_bold = fonts.families[&FontFamily::Proportional].clone();
    settings_bold.splice(0..0, kanji_bold.clone());
    settings_bold.extend(symbols.clone());
    fonts.families.insert(FontFamily::Name(SETTINGS_BOLD.into()), settings_bold);
    mono.splice(0..0, [custom, menlo, kanji.clone(), symbols.clone()].into_iter().flatten());
    bold_list.splice(0..0, [custom_bold, menlo_bold, kanji_bold, symbols.clone()].into_iter().flatten());
    fonts.families.insert(FontFamily::Monospace, mono);
    fonts.families.insert(bold, bold_list);
    let settings_fonts = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
    settings_fonts.extend([kanji, symbols].into_iter().flatten());
    ctx.set_fonts(fonts);
    if found { Ok(()) } else { Err(t!("error.font", family = family)) }
}
