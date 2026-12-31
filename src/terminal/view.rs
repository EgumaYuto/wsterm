//! The terminal view: lays out the grid and runs input and drawing in order.

use eframe::egui::{self, Color32, EventFilter, FontId, IMEPurpose, Sense, Ui, Vec2, output::IMEOutput, vec2};

use super::link::Link;
use super::session::{Session, Size};
use crate::style::Style;

#[derive(Default)]
pub struct TermView {
    /// Text being composed in the IME.
    pub(super) preedit: String,
    pub(super) scroll: f32,
    /// Link under the pointer while Cmd is held.
    pub(super) link: Option<Link>,
    /// Whether the current mouse press is being reported to the program.
    pub(super) reporting: bool,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style;
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    /// Clicks a URL printed by a real shell, without a window.
    #[test]
    fn cmd_click_opens_a_link() {
        let style = style::parse("").unwrap();
        let (tx, _rx) = mpsc::channel();
        let size = Size { cols: 80, rows: 24, cell_w: 8, cell_h: 16 };
        let mut session = Session::spawn(1, None, None, size, tx, Arc::new(|| {})).unwrap();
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
