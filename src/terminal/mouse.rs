//! Handles scrolling, links, selection and mouse reporting.

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{TermMode, viewport_to_point};
use eframe::egui::{self, Rect, Ui, Vec2};

use super::link;
use super::session::Session;
use super::view::TermView;

impl TermView {
    pub(super) fn mouse(&mut self, ui: &Ui, session: &Session, response: &egui::Response, area: Rect, cell: Vec2) {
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
}
