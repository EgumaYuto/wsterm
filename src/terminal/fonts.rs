//! Loads the fonts of the terminal and the UI.

use std::sync::Arc;

use eframe::egui::{self, FontFamily};

use crate::i18n::t;

/// Font family for bold text outside the terminal.
pub const UI_BOLD: &str = "ui-bold";

/// Loads fonts. If `family` is not installed, uses Menlo and returns an error.
pub fn install_fonts(ctx: &egui::Context, family: &str) -> Result<(), String> {
    let mut fonts = egui::FontDefinitions::default();
    let bold = FontFamily::Name("bold".into());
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
    let mut ui_bold = fonts.families[&FontFamily::Proportional].clone();
    ui_bold.splice(0..0, kanji_bold.clone());
    ui_bold.extend(symbols.clone());
    fonts.families.insert(FontFamily::Name(UI_BOLD.into()), ui_bold);
    mono.splice(0..0, [custom, menlo, kanji.clone(), symbols.clone()].into_iter().flatten());
    bold_list.splice(0..0, [custom_bold, menlo_bold, kanji_bold, symbols.clone()].into_iter().flatten());
    fonts.families.insert(FontFamily::Monospace, mono);
    fonts.families.insert(bold, bold_list);
    let ui_fonts = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
    ui_fonts.extend([kanji, symbols].into_iter().flatten());
    ctx.set_fonts(fonts);
    if found { Ok(()) } else { Err(t!("error.font", family = family)) }
}
