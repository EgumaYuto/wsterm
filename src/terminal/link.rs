//! Finds links in the terminal.

use std::ops::Range;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;

const SCHEMES: [&str; 3] = ["https://", "http://", "mailto:"];

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub url: String,
    /// Cells to underline.
    pub cells: Vec<Point>,
}

/// The link at `point`: one set by the program (OSC 8), or a URL in the text.
pub fn at<T>(term: &Term<T>, point: Point) -> Option<Link> {
    let line = logical_line(term, point.line);
    let index = line.iter().position(|&(_, p)| p == point)?;
    let grid = term.grid();
    if let Some(link) = grid[point.line][point.column].hyperlink() {
        // Programs control these, so open only the schemes that are safe to hand to the system.
        if !SCHEMES.iter().any(|s| link.uri().starts_with(s)) {
            return None;
        }
        let same = |&&(_, p): &&(char, Point)| grid[p.line][p.column].hyperlink().as_ref() == Some(&link);
        let cells = line.iter().filter(same).map(|&(_, p)| p).collect();
        return Some(Link { url: link.uri().to_owned(), cells });
    }
    let chars: Vec<char> = line.iter().map(|&(c, _)| c).collect();
    let range = url_at(&chars, index)?;
    Some(Link { url: chars[range.clone()].iter().collect(), cells: line[range].iter().map(|&(_, p)| p).collect() })
}

/// The whole line that `line` is part of, joining rows that the terminal wrapped.
fn logical_line<T>(term: &Term<T>, line: Line) -> Vec<(char, Point)> {
    let grid = term.grid();
    let last = Column(term.columns() - 1);
    let wrapped = |l: Line| grid[l][last].flags.contains(Flags::WRAPLINE);
    let (mut first, mut end) = (line, line);
    while first > term.topmost_line() && wrapped(first - 1) {
        first -= 1;
    }
    while end < term.bottommost_line() && wrapped(end) {
        end += 1;
    }
    let mut cells = Vec::new();
    while first <= end {
        cells.extend((0..=last.0).map(|c| (grid[first][Column(c)].c, Point::new(first, Column(c)))));
        first += 1;
    }
    cells
}

fn url_at(chars: &[char], index: usize) -> Option<Range<usize>> {
    // URLs are ASCII. This also ends them at Japanese text that follows without a space.
    let in_url = |c: char| c.is_ascii_graphic() && !matches!(c, '"' | '<' | '>' | '`' | '|' | '\\' | '^' | '{' | '}');
    if !in_url(*chars.get(index)?) {
        return None;
    }
    let from = chars[..index].iter().rposition(|&c| !in_url(c)).map_or(0, |i| i + 1);
    let to = chars[index..].iter().position(|&c| !in_url(c)).map_or(chars.len(), |i| index + i);
    let starts_url = |i: usize| SCHEMES.iter().any(|s| s.chars().eq(chars[i..to].iter().copied().take(s.len())));
    let start = (from..=index).rev().find(|&i| starts_url(i))?;
    let mut end = to;
    // Drop punctuation that belongs to the sentence, such as the ")" in "(see https://example.com)."
    while end > start {
        let count = |c: char| chars[start..end].iter().filter(|&&x| x == c).count();
        let trailing = match chars[end - 1] {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' => true,
            ')' => count(')') > count('('),
            ']' => count(']') > count('['),
            _ => false,
        };
        if !trailing {
            break;
        }
        end -= 1;
    }
    let bare = SCHEMES.iter().any(|s| s.len() == end - start);
    (index < end && !bare).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::session::Size;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    /// The URL found at the character marked by the first "^" in `text`, which is removed.
    fn url(text: &str) -> Option<String> {
        let index = text.chars().position(|c| c == '^').unwrap();
        let chars: Vec<char> = text.replacen('^', "", 1).chars().collect();
        url_at(&chars, index).map(|r| chars[r].iter().collect())
    }

    #[test]
    fn finds_urls_in_text() {
        let some = |s: &str| Some(s.to_owned());
        assert_eq!(url("see https://ex^ample.com/a?b=c#d now"), some("https://example.com/a?b=c#d"));
        assert_eq!(url("^https://example.com"), some("https://example.com"));
        assert_eq!(url("(https://example.co^m)."), some("https://example.com"));
        assert_eq!(url("[x](https://en.wikipedia.org/wiki/A_^(b))"), some("https://en.wikipedia.org/wiki/A_(b)"));
        assert_eq!(url("詳細はhttps://example.com/^xを見る"), some("https://example.com/x"));
        assert_eq!(url("https://a.example,https://^b.example"), some("https://b.example"));
        assert_eq!(url("no^ link https://example.com"), None);
        assert_eq!(url("https://example.com ^ "), None);
        assert_eq!(url("https:/^/"), None);
        assert_eq!(url("file:///etc/pass^wd"), None);
    }

    fn term(cols: usize, bytes: &[u8]) -> Term<VoidListener> {
        let size = Size { cols, rows: 5, cell_w: 8, cell_h: 16 };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new().advance(&mut term, bytes);
        term
    }

    #[test]
    fn joins_wrapped_rows() {
        let term = term(10, b"a https://example.com/path b");
        for point in [Point::new(Line(0), Column(4)), Point::new(Line(1), Column(3)), Point::new(Line(2), Column(2))] {
            let link = at(&term, point).unwrap();
            assert_eq!(link.url, "https://example.com/path");
            assert_eq!(link.cells.len(), link.url.len());
        }
        assert_eq!(at(&term, Point::new(Line(0), Column(0))), None);
    }

    #[test]
    fn follows_osc8_but_not_unsafe_schemes() {
        let term = term(
            40,
            b"\x1b]8;;https://example.com\x1b\\docs\x1b]8;;\x1b\\ \x1b]8;;file:///x.command\x1b\\run\x1b]8;;\x1b\\",
        );
        let link = at(&term, Point::new(Line(0), Column(1))).unwrap();
        assert_eq!((link.url.as_str(), link.cells.len()), ("https://example.com", 4));
        assert_eq!(at(&term, Point::new(Line(0), Column(6))), None);
    }
}
