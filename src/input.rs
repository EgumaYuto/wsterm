//! Converts key input to terminal bytes.

use eframe::egui::{Key, Modifiers};

pub fn encode_key(key: Key, m: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let bytes: &[u8] = match key {
        // Claude Code reads ESC CR as a newline that does not submit.
        Key::Enter if m.shift || m.alt => b"\x1b\r",
        Key::Enter => b"\r",
        Key::Tab if m.shift => b"\x1b[Z",
        Key::Tab => b"\t",
        Key::Escape => b"\x1b",
        Key::Backspace if m.command => b"\x15",
        Key::Backspace if m.alt => b"\x1b\x7f",
        Key::Backspace => b"\x7f",
        Key::ArrowLeft if m.command => b"\x01",
        Key::ArrowRight if m.command => b"\x05",
        Key::ArrowLeft if m.alt => b"\x1bb",
        Key::ArrowRight if m.alt => b"\x1bf",
        Key::ArrowUp => return Some(cursor(b'A', m, app_cursor)),
        Key::ArrowDown => return Some(cursor(b'B', m, app_cursor)),
        Key::ArrowRight => return Some(cursor(b'C', m, app_cursor)),
        Key::ArrowLeft => return Some(cursor(b'D', m, app_cursor)),
        Key::Home => return Some(cursor(b'H', m, app_cursor)),
        Key::End => return Some(cursor(b'F', m, app_cursor)),
        Key::Insert => b"\x1b[2~",
        Key::Delete => b"\x1b[3~",
        Key::PageUp => b"\x1b[5~",
        Key::PageDown => b"\x1b[6~",
        Key::F1 => b"\x1bOP",
        Key::F2 => b"\x1bOQ",
        Key::F3 => b"\x1bOR",
        Key::F4 => b"\x1bOS",
        Key::F5 => b"\x1b[15~",
        Key::F6 => b"\x1b[17~",
        Key::F7 => b"\x1b[18~",
        Key::F8 => b"\x1b[19~",
        Key::F9 => b"\x1b[20~",
        Key::F10 => b"\x1b[21~",
        Key::F11 => b"\x1b[23~",
        Key::F12 => b"\x1b[24~",
        _ if m.ctrl => return control(key).map(|b| vec![b]),
        _ => return None,
    };
    Some(bytes.to_vec())
}

fn cursor(code: u8, m: Modifiers, app: bool) -> Vec<u8> {
    let n = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    if n > 1 {
        format!("\x1b[1;{n}{}", code as char).into_bytes()
    } else {
        vec![0x1b, if app { b'O' } else { b'[' }, code]
    }
}

fn control(key: Key) -> Option<u8> {
    Some(match key {
        Key::Space => 0,
        Key::OpenBracket => 0x1b,
        Key::Backslash => 0x1c,
        Key::CloseBracket => 0x1d,
        Key::Minus | Key::Slash => 0x1f,
        _ => match key.name().as_bytes() {
            [c @ b'A'..=b'Z'] => c - b'A' + 1,
            _ => return None,
        },
    })
}

pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    // Strip ESC so that pasted text cannot break out of bracketed paste.
    let text = text.replace('\x1b', "").replace("\r\n", "\r").replace('\n', "\r");
    if bracketed { format!("\x1b[200~{text}\x1b[201~") } else { text }.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let none = Modifiers::NONE;
        assert_eq!(encode_key(Key::C, Modifiers::CTRL, false).unwrap(), b"\x03");
        assert_eq!(encode_key(Key::C, none, false), None);
        assert_eq!(encode_key(Key::ArrowUp, none, false).unwrap(), b"\x1b[A");
        assert_eq!(encode_key(Key::ArrowUp, none, true).unwrap(), b"\x1bOA");
        assert_eq!(encode_key(Key::ArrowUp, Modifiers::SHIFT, true).unwrap(), b"\x1b[1;2A");
        assert_eq!(encode_key(Key::Enter, Modifiers::SHIFT, false).unwrap(), b"\x1b\r");
    }

    #[test]
    fn paste_cannot_escape_brackets() {
        assert_eq!(encode_paste("a\x1b[201~\nb", true), b"\x1b[200~a[201~\rb\x1b[201~");
    }
}
