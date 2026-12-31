//! Sends key input, IME text and pasted text to the shell.

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::TermMode;
use eframe::egui::{Event, ImeEvent, Ui};

use super::input;
use super::session::Session;
use super::view::TermView;

impl TermView {
    pub(super) fn keyboard(&mut self, ui: &Ui, session: &Session) {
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
}
