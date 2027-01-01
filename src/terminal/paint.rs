//! Draws the terminal grid, the cursor and the text being composed.

use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::point_to_viewport;
use alacritty_terminal::vte::ansi::{CursorShape, NamedColor};
use eframe::egui::{Align2, Color32, FontFamily, FontId, Rect, Stroke, StrokeKind, Ui, Vec2, vec2};
use unicode_width::UnicodeWidthChar;

use super::colors::{indexed, resolve};
use super::fonts::BOLD;
use super::session::Session;
use super::view::TermView;
use crate::style;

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

impl TermView {
    /// Paints the terminal and returns the cursor rectangle.
    #[expect(clippy::too_many_arguments)]
    pub(super) fn paint(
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
        let bold = FontId::new(font_size, FontFamily::Name(BOLD.into()));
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

    #[test]
    fn composed_text_follows_the_grid() {
        let widths = |s| clusters(s).into_iter().map(|(_, w)| w).collect::<Vec<_>>();
        assert_eq!(widths("日本go"), [2, 2, 1, 1]);
        assert_eq!(widths("ｶﾅ、"), [1, 1, 2]);
        // A combining dakuten stays with its character.
        assert_eq!(clusters("か\u{3099}き"), [("か\u{3099}".into(), 2), ("き".into(), 2)]);
        assert!(clusters("").is_empty());
    }
}
