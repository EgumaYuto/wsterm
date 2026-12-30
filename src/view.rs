//! Draws the terminal grid and handles keyboard and mouse input.

use std::sync::Arc;

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{TermMode, point_to_viewport, viewport_to_point};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use eframe::egui::{
    self, Align2, Color32, Event, EventFilter, FontFamily, FontId, IMEPurpose, ImeEvent, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2, output::IMEOutput, vec2,
};
use unicode_width::UnicodeWidthChar;

use crate::i18n::t;
use crate::input;
use crate::link::{self, Link};
use crate::session::{Session, Size};
use crate::style::{self, Style};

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

/// Paints the title bar, because macOS leaves it unpainted in windows of a transparent app.
/// The window needs a full-size content view. `right` adds controls at the right end.
pub fn title_bar(ui: &mut Ui, title: &str, fill: Color32, text: Color32, right: impl FnOnce(&mut Ui)) {
    /// Height of the macOS title bar.
    const HEIGHT: f32 = 28.0;
    if ui.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    let frame = egui::Frame::new().fill(fill);
    egui::Panel::top("title_bar").exact_size(HEIGHT).frame(frame).show_separator_line(false).show(ui, |ui| {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if response.double_clicked() {
            let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        } else if response.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        // Leave the same room on both sides for the window buttons and `right`, to keep the title centered.
        let font = FontId::new(13.0, egui::FontFamily::Name(UI_BOLD.into()));
        let title = egui::RichText::new(title).font(font).color(text);
        ui.put(rect.shrink2(vec2(160.0, 0.0)), egui::Label::new(title).truncate().selectable(false));
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 0.0))).layout(layout), right);
    });
}

fn resolve(color: Color, colors: &Colors, style: &style::Colors) -> Color32 {
    match color {
        Color::Spec(Rgb { r, g, b }) => Color32::from_rgb(r, g, b),
        Color::Indexed(i) => indexed(i as usize, colors, style),
        Color::Named(n) => indexed(n as usize, colors, style),
    }
}

/// Splits text into characters with their combining marks, and the number of columns each takes.
fn clusters(text: &str) -> Vec<(String, usize)> {
    let mut clusters: Vec<(String, usize)> = Vec::new();
    for c in text.chars() {
        match (c.width().unwrap_or(0), clusters.last_mut()) {
            (0, Some((last, _))) => last.push(c),
            (0, None) => {}
            (width, _) => clusters.push((c.into(), width)),
        }
    }
    clusters
}

#[derive(Default)]
pub struct TermView {
    /// Text being composed in the IME.
    preedit: String,
    scroll: f32,
    /// Link under the pointer while Cmd is held.
    link: Option<Link>,
    /// Whether the current mouse press is being reported to the program.
    reporting: bool,
}

impl TermView {
    /// Size of one cell. `line_height` multiplies the row height.
    fn cell_size(ctx: &egui::Context, font_size: f32, line_height: f32) -> Vec2 {
        ctx.fonts_mut(|f| {
            let font = FontId::monospace(font_size);
            let run = f.layout_no_wrap("M".repeat(100), font.clone(), Color32::WHITE);
            vec2(run.size().x / 100.0, (f.row_height(&font) * line_height).ceil())
        })
    }

    /// Ignores key input while `focused` is false, such as during a rename.
    pub fn show(&mut self, ui: &mut Ui, session: &mut Session, style: &Style, font_size: f32, focused: bool) {
        let ctx = ui.ctx().clone();
        let cell = Self::cell_size(&ctx, font_size, style.font.line_height);
        let (outer, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let area = outer.shrink(style.layout.padding);
        session.resize(Size {
            cols: ((area.width() / cell.x) as usize).max(2),
            rows: ((area.height() / cell.y) as usize).max(1),
            cell_w: cell.x.round() as u16,
            cell_h: cell.y as u16,
        });

        if focused {
            if !response.has_focus() {
                response.request_focus();
            }
            let filter = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
            self.keyboard(ui, session);
        } else {
            self.preedit.clear();
        }
        self.mouse(ui, session, &response, area, cell);
        let cursor = self.paint(ui, session, &style.colors, outer, area, cell, font_size, focused);

        if focused {
            ui.output_mut(|o| {
                o.ime = Some(IMEOutput {
                    purpose: IMEPurpose::Terminal,
                    rect: area,
                    cursor_rect: cursor,
                    should_interrupt_composition: false,
                });
            });
        }
    }

    fn keyboard(&mut self, ui: &Ui, session: &Session) {
        let events = ui.input(|i| i.events.clone());
        let mode = *session.term.lock().mode();
        // Enter and arrow keys during or right after composition belong to the IME, not the terminal.
        let ime_busy = !self.preedit.is_empty() || events.iter().any(|e| matches!(e, Event::Ime(_)));
        for event in events {
            let bytes = match event {
                Event::Ime(ImeEvent::Preedit { text, .. }) => {
                    self.preedit = text;
                    continue;
                }
                Event::Ime(ImeEvent::Commit(text)) => {
                    self.preedit.clear();
                    text.into_bytes()
                }
                Event::Text(text) => text.into_bytes(),
                Event::Paste(text) => input::encode_paste(&text, mode.contains(TermMode::BRACKETED_PASTE)),
                // Images cannot be sent as bytes. Send Ctrl+V and let Claude Code read the clipboard.
                Event::PasteImage(_) => vec![0x16],
                Event::Copy => {
                    if let Some(text) = session.term.lock().selection_to_string() {
                        ui.ctx().copy_text(text);
                    }
                    continue;
                }
                Event::Key { key, pressed: true, modifiers, .. } if !ime_busy => {
                    match input::encode_key(key, modifiers, mode.contains(TermMode::APP_CURSOR)) {
                        Some(bytes) => bytes,
                        None => continue,
                    }
                }
                _ => continue,
            };
            let mut term = session.term.lock();
            term.selection = None;
            term.scroll_display(Scroll::Bottom);
            drop(term);
            session.write(bytes);
        }
    }

    fn mouse(&mut self, ui: &Ui, session: &Session, response: &egui::Response, area: Rect, cell: Vec2) {
        self.link = None;
        let Some(pos) = response.interact_pointer_pos().or(response.hover_pos()) else { return };
        let size = session.size;
        let x = ((pos.x - area.left()) / cell.x).max(0.0);
        let y = ((pos.y - area.top()) / cell.y).max(0.0);
        let viewport = Point::new((y as usize).min(size.rows - 1), Column((x as usize).min(size.cols - 1)));
        let side = if x.fract() < 0.5 { Side::Left } else { Side::Right };
        let shift = ui.input(|i| i.modifiers.shift);
        let mode = *session.term.lock().mode();
        let sgr = mode.contains(TermMode::SGR_MOUSE) && mode.intersects(TermMode::MOUSE_MODE) && !shift;
        let report = |button: u8, press: bool| {
            let (col, row) = (viewport.column.0 + 1, viewport.line + 1);
            let end = if press { 'M' } else { 'm' };
            session.write(format!("\x1b[<{button};{col};{row}{end}").into_bytes());
        };

        if response.contains_pointer() {
            self.scroll += ui.input(|i| i.smooth_scroll_delta().y) / cell.y;
            let lines = self.scroll.trunc();
            self.scroll -= lines;
            let lines = lines as i32;
            if lines != 0 {
                let up = lines > 0;
                if sgr {
                    (0..lines.abs()).for_each(|_| report(if up { 64 } else { 65 }, true));
                } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                    let key: &[u8] = if up { b"\x1b[A" } else { b"\x1b[B" };
                    session.write(key.repeat(lines.unsigned_abs() as usize));
                } else {
                    session.term.lock().scroll_display(Scroll::Delta(lines));
                }
            }
        }

        if !self.reporting && response.contains_pointer() && ui.input(|i| i.modifiers.command) {
            let term = session.term.lock();
            self.link = link::at(&term, viewport_to_point(term.grid().display_offset(), viewport));
        }
        if let Some(link) = &self.link {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if ui.input(|i| i.pointer.primary_pressed()) {
                ui.ctx().open_url(egui::OpenUrl::new_tab(&link.url));
            }
            return;
        }

        let (pressed, released) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
        if sgr && pressed && response.contains_pointer() {
            self.reporting = true;
            report(0, true);
        } else if self.reporting {
            if released {
                self.reporting = false;
                report(0, false);
            } else if response.dragged()
                && response.drag_delta() != Vec2::ZERO
                && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
            {
                report(32, true);
            }
        } else {
            let mut term = session.term.lock();
            let point = viewport_to_point(term.grid().display_offset(), viewport);
            if response.triple_clicked() {
                term.selection = Some(Selection::new(SelectionType::Lines, point, side));
            } else if response.double_clicked() {
                term.selection = Some(Selection::new(SelectionType::Semantic, point, side));
            } else if pressed && response.contains_pointer() {
                term.selection = Some(Selection::new(SelectionType::Simple, point, side));
            } else if response.dragged()
                && let Some(selection) = &mut term.selection
            {
                selection.update(point, side);
            }
        }
    }

    /// Paints the terminal and returns the cursor rectangle.
    #[expect(clippy::too_many_arguments)]
    fn paint(
        &self,
        ui: &Ui,
        session: &Session,
        style: &style::Colors,
        outer: Rect,
        area: Rect,
        cell: Vec2,
        font_size: f32,
        focused: bool,
    ) -> Rect {
        let painter = ui.painter_at(outer);
        let regular = FontId::monospace(font_size);
        let bold = FontId::new(font_size, FontFamily::Name("bold".into()));
        // Keep text vertically centered whatever the line height.
        let text_y = (cell.y - ui.ctx().fonts_mut(|f| f.row_height(&regular))) / 2.0;

        let term = session.term.lock();
        let content = term.renderable_content();
        let (colors, offset) = (content.colors, content.display_offset);
        let default_bg = indexed(NamedColor::Background as usize, colors, style);
        let cursor_color = indexed(NamedColor::Cursor as usize, colors, style);
        // The panel already painted the normal background, and painting twice would change the
        // opacity. Paint only if OSC 11 changed it.
        if default_bg != style.background {
            painter.rect_filled(outer, 0.0, default_bg);
        }

        let rect_at = |line: usize, col: usize, width: usize| {
            let min = area.min + vec2(col as f32 * cell.x, line as f32 * cell.y);
            Rect::from_min_size(min, vec2(width as f32 * cell.x, cell.y))
        };
        let cursor_at = point_to_viewport(offset, content.cursor.point).filter(|p| p.line < session.size.rows);
        let block = focused && content.cursor.shape == CursorShape::Block && self.preedit.is_empty();
        let mut texts: Vec<(Rect, String, bool, Color32)> = Vec::new();

        for item in content.display_iter {
            let Some(at) = point_to_viewport(offset, item.point) else { continue };
            let flags = item.flags;
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let rect = rect_at(at.line, at.column.0, if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 });
            let mut fg = resolve(item.fg, colors, style);
            let mut bg = resolve(item.bg, colors, style);
            if flags.contains(Flags::DIM) {
                fg = fg.lerp_to_gamma(bg, 0.4);
            }
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if content.selection.is_some_and(|s| s.contains(item.point)) {
                bg = style.selection;
            }
            if block && cursor_at == Some(at) {
                (fg, bg) = (default_bg, cursor_color);
            }
            if bg != default_bg {
                painter.rect_filled(rect, 0.0, bg);
            }
            let linked = self.link.as_ref().is_some_and(|l| l.cells.contains(&item.point));
            if linked || flags.intersects(Flags::ALL_UNDERLINES) {
                painter.hline(rect.x_range(), rect.bottom() - 1.5, Stroke::new(1.0, fg));
            }
            if flags.contains(Flags::STRIKEOUT) {
                painter.hline(rect.x_range(), rect.center().y, Stroke::new(1.0, fg));
            }
            if flags.contains(Flags::HIDDEN) || item.c == ' ' || item.c == '\t' {
                continue;
            }
            let is_bold = flags.contains(Flags::BOLD);
            // Draw adjacent ASCII with the same style as one run. Draw the rest one by one to keep columns aligned.
            if item.c.is_ascii()
                && let Some((run, text, b, color)) = texts.last_mut()
                && text.is_ascii()
                && (*b, *color) == (is_bold, fg)
                && run.top() == rect.top()
                && (run.right() - rect.left()).abs() < 0.01
            {
                text.push(item.c);
                *run = run.union(rect);
                continue;
            }
            // Claude Code's ⏺ falls back to an emoji font, so draw a similar character instead.
            let mut text = String::from(if item.c == '⏺' { '●' } else { item.c });
            text.extend(item.zerowidth().into_iter().flatten());
            texts.push((rect, text, is_bold, fg));
        }
        let cursor_shape = content.cursor.shape;
        drop(term);

        let draw = |rect: Rect, text: String, is_bold: bool, color: Color32| {
            let font = if is_bold { &bold } else { &regular };
            let (pos, align) = if text.is_ascii() {
                (rect.left_top(), Align2::LEFT_TOP)
            } else {
                (rect.center_top(), Align2::CENTER_TOP)
            };
            painter.text(pos + vec2(0.0, text_y), align, text, font.clone(), color);
        };
        for (rect, text, is_bold, color) in texts {
            draw(rect, text, is_bold, color);
        }

        let Some(at) = cursor_at else { return Rect::from_min_size(area.left_bottom(), Vec2::ZERO) };
        let cursor = rect_at(at.line, at.column.0, 1);
        match cursor_shape {
            CursorShape::Hidden => {}
            CursorShape::Beam => drop(painter.rect_filled(cursor.with_max_x(cursor.left() + 2.0), 0.0, cursor_color)),
            CursorShape::Underline => {
                let _ = painter.rect_filled(cursor.with_min_y(cursor.bottom() - 2.0), 0.0, cursor_color);
            }
            _ if block => {}
            _ => drop(painter.rect_stroke(cursor, 0.0, Stroke::new(1.0, cursor_color), StrokeKind::Inside)),
        }
        if self.preedit.is_empty() {
            return cursor;
        }
        // Use the grid's spacing, so that the text does not move when it is committed.
        let clusters = clusters(&self.preedit);
        let columns: usize = clusters.iter().map(|(_, width)| width).sum();
        let start = at.column.0.min(session.size.cols.saturating_sub(columns));
        let rect = rect_at(at.line, start, columns);
        painter.rect_filled(rect, 0.0, style.selection);
        painter.hline(rect.x_range(), rect.bottom() - 1.0, Stroke::new(1.0, style.foreground));
        let mut column = start;
        for (text, width) in clusters {
            draw(rect_at(at.line, column, width), text, false, style.foreground);
            column += width;
        }
        rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Modifiers, PointerButton, Pos2, pos2};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    #[test]
    fn composed_text_follows_the_grid() {
        let widths = |s| clusters(s).into_iter().map(|(_, w)| w).collect::<Vec<_>>();
        assert_eq!(widths("日本go"), [2, 2, 1, 1]);
        assert_eq!(widths("ｶﾅ、"), [1, 1, 2]);
        // A combining dakuten stays with its character.
        assert_eq!(clusters("か\u{3099}き"), [("か\u{3099}".into(), 2), ("き".into(), 2)]);
        assert!(clusters("").is_empty());
    }

    /// Clicks a URL printed by a real shell, without a window.
    #[test]
    fn cmd_click_opens_a_link() {
        let style = style::parse("").unwrap();
        let (tx, _rx) = mpsc::channel();
        let size = Size { cols: 80, rows: 24, cell_w: 8, cell_h: 16 };
        let mut session = Session::spawn(1, None, size, tx, Arc::new(|| {})).unwrap();
        let mut view = TermView::default();
        let ctx = egui::Context::default();
        let frame = |session: &mut Session, view: &mut TermView, events: Vec<Event>| {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0)));
            let raw = egui::RawInput { screen_rect, events, ..Default::default() };
            let mut output = ctx.run_ui(raw, |ui| view.show(ui, session, &style, 13.0, true));
            output.textures_delta.clear();
            let urls = output.platform_output.commands.into_iter().filter_map(|c| match c {
                egui::OutputCommand::OpenUrl(open) => Some(open.url),
                _ => None,
            });
            (urls.collect::<Vec<_>>(), TermView::cell_size(&ctx, 13.0, style.font.line_height))
        };
        let (_, cell) = frame(&mut session, &mut view, vec![]);

        // Also turn on mouse reporting, as Claude Code does. The URL is only complete in the output.
        session.write("printf '\\033[?1000h\\033[?1006h'; echo https://example.com/$((40+2))\r".as_bytes());
        let end = Instant::now() + Duration::from_secs(20);
        let point = loop {
            assert!(Instant::now() < end, "timeout: the URL did not appear");
            std::thread::sleep(Duration::from_millis(50));
            let term = session.term.lock();
            let cells: Vec<_> = term.grid().display_iter().map(|c| (c.c, c.point)).collect();
            let text: Vec<char> = "https://example.com/42".chars().collect();
            let found = cells.windows(text.len()).find(|w| w.iter().map(|c| c.0).eq(text.iter().copied()));
            if let Some(cells) = found {
                break cells[3].1;
            }
        };

        let padding = style.layout.padding;
        let pos =
            pos2(padding + (point.column.0 as f32 + 0.5) * cell.x, padding + (point.line.0 as f32 + 0.5) * cell.y);
        let cmd = Modifiers { mac_cmd: true, command: true, ..Default::default() };
        let click =
            |pressed, modifiers| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        let mut step = |events| frame(&mut session, &mut view, events).0;

        step(vec![Event::PointerMoved(pos)]);
        assert!(step(vec![click(true, Modifiers::NONE)]).is_empty());
        assert!(step(vec![click(false, Modifiers::NONE)]).is_empty());
        assert!(step(vec![Event::ModifiersChanged(cmd)]).is_empty());
        assert_eq!(step(vec![click(true, cmd)]), ["https://example.com/42"]);
        assert!(step(vec![click(false, cmd)]).is_empty());
        assert_eq!(view.link.as_ref().map(|l| l.cells.len()), Some(22));
        frame(&mut session, &mut view, vec![Event::ModifiersChanged(Modifiers::NONE)]);
        assert_eq!(view.link, None);
    }
}
