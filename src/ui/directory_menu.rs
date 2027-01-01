//! The menu of the last chosen directories, shown over the window.

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align2, Event, EventFilter, FontId, FontSelection, Id, Key, Modifiers, Order, Pos2, Rect, RichText, Sense,
    TextStyle, TextWrapMode, Ui, WidgetText, pos2, vec2,
};

use crate::app::command::{Command, Destination};
use crate::i18n::t;
use crate::style::Colors;

const WIDTH: f32 = 380.0;
/// Space between the menu and the edges of the window.
const MARGIN: f32 = 8.0;
const PADDING: f32 = 5.0;
/// Height of the line between the directories and the other entries, with the space around it.
const SEPARATOR: f32 = 9.0;

fn area_id() -> Id {
    Id::unique("directory menu")
}

/// The button that the menu belongs to. The sidebar says where it is.
pub fn set_button(ctx: &egui::Context, rect: Rect) {
    ctx.data_mut(|d| d.insert_temp(area_id().with("button"), rect));
}

/// Open while the app holds it. The commands it returns close it.
pub struct DirectoryMenu {
    /// Where the new tab goes.
    destination: Destination,
    /// Never changes while the menu shows, so that entries do not move away from the pointer.
    dirs: Vec<PathBuf>,
    /// Index of an entry: the directories, and then the other two.
    selected: usize,
    /// The selected entry must become visible.
    reveal: bool,
}

/// What an entry shows.
enum Entry<'a> {
    Directory(&'a Path),
    /// With the shortcut for it, if there is one.
    Action(&'static str, &'static str),
}

impl DirectoryMenu {
    pub fn new(destination: Destination, dirs: Vec<PathBuf>) -> Self {
        Self { destination, dirs, selected: 0, reveal: true }
    }

    fn count(&self) -> usize {
        self.dirs.len() + 2
    }

    /// What choosing the entry at this index does.
    fn command(&self, index: usize) -> Command {
        match self.dirs.get(index) {
            Some(dir) => Command::OpenRecent(dir.clone(), self.destination),
            None if index == self.dirs.len() => Command::ChooseDirectory(self.destination),
            None => Command::ClearRecent,
        }
    }

    fn entry(&self, index: usize) -> Entry<'_> {
        match self.dirs.get(index) {
            Some(dir) => Entry::Directory(dir),
            None if index == self.dirs.len() => Entry::Action(t!("directories.another"), "⌘O"),
            None => Entry::Action(t!("directories.clear"), ""),
        }
    }

    /// Takes all key input of this frame, so that nothing behind the menu gets it.
    pub fn keys(&mut self, ctx: &egui::Context) -> Option<Command> {
        let mut keys = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|event| match event {
                Event::Key { key, pressed, repeat, modifiers, .. } => {
                    if *pressed {
                        keys.push((*key, *modifiers, *repeat));
                    }
                    false
                }
                Event::Text(_) | Event::Ime(_) => false,
                Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) => false,
                _ => true,
            });
        });
        for (key, modifiers, repeat) in keys {
            let step = match key {
                Key::ArrowDown => 1,
                Key::ArrowUp => self.count() - 1,
                Key::Escape => return Some(Command::CloseMenu),
                // Holding the keys down must not choose anything.
                Key::Enter if !repeat => return Some(self.command(self.selected)),
                Key::O if !repeat && modifiers.matches_logically(Modifiers::COMMAND) => {
                    return Some(Command::ChooseDirectory(self.destination));
                }
                _ => continue,
            };
            self.selected = (self.selected + step) % self.count();
            self.reveal = true;
        }
        None
    }

    /// Draws the menu over everything else, which gets no clicks. Shows paths in `home` with `~`.
    pub fn show(&mut self, ctx: &egui::Context, home: Option<&Path>, colors: &Colors) -> Option<Command> {
        let area = area();
        ctx.memory_mut(|m| m.set_modal_layer(area.layer()));
        let command = area.show(ctx, |ui| {
            let window = ui.ctx().content_rect();
            let behind = ui.allocate_rect(window, Sense::click_and_drag());
            // Otherwise Tab would move the focus to an entry.
            behind.request_focus();
            let filter = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            ui.memory_mut(|m| m.set_focus_lock_filter(behind.id, filter));

            let chosen = self.menu(ui, window, home, colors);
            // The second click of a double click on the button must not close what the first one opened.
            let clicked = behind.clicked() && !behind.double_clicked() && !behind.triple_clicked();
            let elsewhere = clicked || behind.secondary_clicked() || behind.drag_stopped();
            chosen.map(|index| self.command(index)).or(elsewhere.then_some(Command::CloseMenu))
        });
        if command.inner.is_some() {
            let now = ctx.input(|i| i.time);
            ctx.data_mut(|d| d.insert_temp(area_id().with("clicked"), now));
        }
        command.inner
    }

    /// Returns the index of the clicked entry.
    fn menu(&mut self, ui: &mut Ui, window: Rect, home: Option<&Path>, colors: &Colors) -> Option<usize> {
        let fonts = Fonts::new(ui);
        let (directory, action) = (fonts.name_height + fonts.path_height + 8.0, fonts.name_height + 8.0);
        let height = directory * self.dirs.len() as f32 + SEPARATOR + 2.0 * action + 2.0 * PADDING;
        let button = ui.data(|d| d.get_temp::<Rect>(area_id().with("button"))).unwrap_or(Rect::ZERO);
        // In a small window, it can cover the button, but not the title bar with the buttons of macOS.
        let first = pos2(window.left() + MARGIN, button.top());
        let last = window.max - egui::Vec2::splat(MARGIN);
        let size = vec2(WIDTH, height).min(last - first).max(egui::Vec2::ZERO);
        let corner = pos2(button.left(), button.bottom() + 4.0).min(last - size).max(first);
        let rect = Rect::from_min_size(corner, size);

        let visuals = ui.visuals();
        let radius = visuals.menu_corner_radius;
        ui.painter().add(visuals.popup_shadow.as_shape(rect, radius));
        ui.painter().rect(rect, radius, visuals.window_fill, visuals.window_stroke, egui::StrokeKind::Inside);
        // Clicks on the edge of the menu are not clicks elsewhere.
        ui.interact(rect, area_id().with("background"), Sense::click_and_drag());

        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        let (mut clicked, mut pointed) = (None, None);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(PADDING)), |ui| {
            egui::ScrollArea::vertical().id_salt("entries").auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for index in 0..self.count() {
                    if index == self.dirs.len() {
                        let (_, line) = ui.allocate_space(vec2(ui.available_width(), SEPARATOR));
                        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
                        ui.painter().hline(line.x_range(), line.center().y, stroke);
                    }
                    let height = if index < self.dirs.len() { directory } else { action };
                    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
                    let response = ui.interact(rect, area_id().with(index), Sense::click());
                    // A pointer at rest leaves the selection to the keys.
                    if response.hovered() && moved {
                        pointed = Some(index);
                    }
                    if index == self.selected {
                        ui.painter().rect_filled(rect, 4.0, colors.foreground.gamma_multiply_u8(28));
                        if std::mem::take(&mut self.reveal) {
                            ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
                        }
                    }
                    let response = self.paint(ui, rect.shrink2(vec2(8.0, 4.0)), index, response, home, &fonts, colors);
                    // In a small window, the menu can cover the button and then gets the second click of a double click.
                    if response.clicked() && !response.double_clicked() && !response.triple_clicked() {
                        clicked = Some(index);
                    }
                }
            });
        });
        // After drawing, so that a frame never shows two entries as selected.
        if let Some(index) = pointed.filter(|&index| index != self.selected) {
            self.selected = index;
            ui.ctx().request_repaint();
        }
        clicked
    }

    #[expect(clippy::too_many_arguments)]
    fn paint(
        &self,
        ui: &Ui,
        rect: Rect,
        index: usize,
        response: egui::Response,
        home: Option<&Path>,
        fonts: &Fonts,
        colors: &Colors,
    ) -> egui::Response {
        // Cuts off the end if it does not fit.
        let name = |text: &str, width: f32| {
            let text = WidgetText::from(RichText::new(single_line(text)).color(colors.foreground));
            text.into_galley(ui, Some(TextWrapMode::Truncate), width, FontSelection::Default)
        };
        match self.entry(index) {
            Entry::Directory(dir) => {
                let path = single_line(&shown_path(dir, home));
                let last =
                    if path == "~" { "~".into() } else { dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy() };
                let name = name(&last, rect.width());
                let layout = |text: &str| ui.painter().layout_no_wrap(text.into(), fonts.path.clone(), colors.muted);
                let shown = keep_end(&path, |text| layout(text).size().x <= rect.width());
                let cut_off = name.elided || shown != path;
                ui.painter().galley(rect.left_top(), name, colors.foreground);
                let below = rect.left_top() + vec2(0.0, fonts.name_height);
                ui.painter().galley(below, layout(&shown), colors.muted);
                if cut_off { response.on_hover_text(path) } else { response }
            }
            Entry::Action(label, shortcut) => {
                let font = TextStyle::Body.resolve(ui.style());
                let hint = ui.painter().text(rect.right_top(), Align2::RIGHT_TOP, shortcut, font, colors.muted);
                let galley = name(label, (rect.width() - hint.width() - 8.0).max(0.0));
                ui.painter().galley(rect.left_top(), galley, colors.foreground);
                response
            }
        }
    }
}

/// Call while the menu is closed. After a click closed it, nothing gets clicks for a moment, so that the second click
/// of a double click does not hit what was behind the menu.
pub fn cover_after_click(ctx: &egui::Context) {
    let id = area_id().with("clicked");
    let Some(at) = ctx.data(|d| d.get_temp::<f64>(id)) else { return };
    let left = at + ctx.options(|o| o.input_options.max_double_click_delay) - ctx.input(|i| i.time);
    if left <= 0.0 {
        ctx.data_mut(|d| d.remove::<f64>(id));
        return;
    }
    area().show(ctx, |ui| ui.allocate_rect(ui.ctx().content_rect(), Sense::click_and_drag()));
    ctx.request_repaint_after_secs(left as f32);
}

/// Covers the window, so that clicks reach nothing else.
fn area() -> egui::Area {
    egui::Area::new(area_id()).order(Order::Foreground).fixed_pos(Pos2::ZERO).fade_in(false)
}

struct Fonts {
    path: FontId,
    name_height: f32,
    path_height: f32,
}

impl Fonts {
    fn new(ui: &Ui) -> Self {
        let (name, path) = (TextStyle::Body.resolve(ui.style()), TextStyle::Small.resolve(ui.style()));
        let (name_height, path_height) = ui.fonts_mut(|f| (f.row_height(&name), f.row_height(&path)));
        Self { path, name_height, path_height }
    }
}

/// The path with `~` for the home directory.
fn shown_path(dir: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| dir.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => dir.display().to_string(),
    }
}

/// A name can contain line breaks, which would not fit the entry.
fn single_line(text: &str) -> String {
    text.replace(char::is_control, "\u{fffd}")
}

/// Replaces as much of the start with `…` as needed to make the text fit.
fn keep_end(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.into();
    }
    let starts: Vec<usize> = text.char_indices().skip(1).map(|(i, _)| i).collect();
    let first = starts.partition_point(|&i| !fits(&format!("…{}", &text[i..])));
    format!("…{}", starts.get(first).map_or("", |&i| &text[i..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_use_a_tilde_for_the_home_directory() {
        let shown = |dir: &str| shown_path(Path::new(dir), Some(Path::new("/Users/me")));
        assert_eq!(shown("/Users/me"), "~");
        assert_eq!(shown("/Users/me/a/b"), "~/a/b");
        assert_eq!(shown("/Users/meg/a"), "/Users/meg/a");
        assert_eq!(shown("/"), "/");
        assert_eq!(shown_path(Path::new("/a"), None), "/a");
    }

    #[test]
    fn long_paths_keep_their_end() {
        let shorten = |text: &str, max: usize| keep_end(text, |t| t.chars().count() <= max);
        assert_eq!(shorten("~/work/app", 10), "~/work/app");
        assert_eq!(shorten("~/work/app", 9), "…work/app");
        assert_eq!(shorten("~/仕事/アプリ", 5), "…/アプリ");
        assert_eq!(shorten("~/work/app", 1), "…");
        assert_eq!(shorten("~/work/app", 0), "…");
    }
}
