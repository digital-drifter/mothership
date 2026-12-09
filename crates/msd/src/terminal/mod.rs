//! The emulator wrapper: feeds PTY output through alacritty_terminal and a query filter.

mod filter;
mod hooked;
mod listener;

pub use filter::{QueryFilter, QueryKind};

use crate::seed;
use alacritty_terminal::Term;
use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{Color, Processor, Timeout};
use hooked::Hooked;
use listener::Listener;
use std::time::Duration;

/// What one chunk of PTY output turns into.
pub struct Fed {
    /// Bytes for clients: the output with terminal queries removed.
    pub forward: Vec<u8>,
    /// The emulator's answers to those queries, to write back to the PTY.
    pub replies: Vec<u8>,
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// Synchronized updates (`CSI ? 2026 h`) are not held back: nothing here would
/// ever time one out, so a program that died mid-update would freeze the
/// emulator, and its queries would go unanswered.
#[derive(Default)]
struct NoSync;

impl Timeout for NoSync {
    fn set_timeout(&mut self, _: Duration) {}
    fn clear_timeout(&mut self) {}
    fn pending_timeout(&self) -> bool {
        false
    }
}

/// An emulated terminal plus the filter that keeps its queries away from clients.
pub struct Terminal {
    term: Term<Listener>,
    processor: Processor<NoSync>,
    filter: QueryFilter,
    listener: Listener,
    title: Option<String>,
    /// The main screen as it was when the alternate screen was entered. The
    /// emulator hides it while the alternate screen is up, but a seed needs it.
    main_screen: Option<Grid<Cell>>,
    /// The scrolling region (`first`, `last` lines, 0-based) when it is not the whole screen;
    /// the emulator keeps it private.
    region: Option<(usize, usize)>,
}

impl Terminal {
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let listener = Listener::new(cols, rows);
        let config = Config {
            scrolling_history: scrollback,
            kitty_keyboard: false,
            ..Config::default()
        };
        let size = Size {
            cols: cols as usize,
            rows: rows as usize,
        };
        Self {
            term: Term::new(config, &size, listener.clone()),
            processor: Processor::default(),
            filter: QueryFilter::new(),
            listener,
            title: None,
            main_screen: None,
            region: None,
        }
    }

    /// Runs `bytes` through the emulator (which answers most queries) and the
    /// filter (which keeps them from clients). Queries the emulator does not
    /// answer are answered here.
    pub fn feed(&mut self, bytes: &[u8]) -> Fed {
        let mut queries = Vec::new();
        let forward = self.filter.push_queries(bytes, &mut queries);
        let mut replies = Vec::new();
        let mut start = 0;
        for (end, kind) in queries {
            self.advance(&bytes[start..end]);
            start = end;
            replies.extend(self.collect());
            self.answer(kind, &mut replies);
        }
        self.advance(&bytes[start..]);
        replies.extend(self.collect());
        Fed { forward, replies }
    }

    fn answer(&self, kind: QueryKind, replies: &mut Vec<u8>) {
        match kind {
            QueryKind::Xtversion => {
                replies
                    .extend_from_slice(format!("\x1bP>|msd {}\x1b\\", crate::VERSION).as_bytes());
            }
            QueryKind::PrivateCursorPosition => {
                let p = self.term.grid().cursor.point;
                replies.extend_from_slice(
                    format!("\x1b[?{};{}R", p.line.0 + 1, p.column.0 + 1).as_bytes(),
                );
            }
            QueryKind::CellSizePixels => replies.extend_from_slice(b"\x1b[6;16;8t"),
            QueryKind::UnitId => replies.extend_from_slice(b"\x1bP!|00000000\x1b\\"),
            QueryKind::Decrqss => replies.extend_from_slice(b"\x1bP0$r\x1b\\"),
        }
    }

    fn collect(&mut self) -> Vec<u8> {
        let mut shared = self.listener.lock();
        if let Some(title) = shared.title.take() {
            self.title = title;
        }
        std::mem::take(&mut shared.replies)
    }

    fn advance(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut hooked = Hooked {
            term: &mut self.term,
            main: &mut self.main_screen,
            region: &mut self.region,
        };
        self.processor.advance(&mut hooked, bytes);
    }

    fn in_alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let (c, r) = (cols as usize, rows as usize);
        if (self.term.columns(), self.term.screen_lines()) != (c, r) {
            // alacritty reflows its hidden main grid the same way.
            if let Some(main) = &mut self.main_screen {
                main.resize::<Color>(true, r, c);
            }
            // alacritty resets the scrolling region on a resize.
            self.region = None;
        }
        self.term.resize(Size { cols: c, rows: r });
        let mut shared = self.listener.lock();
        shared.cols = cols;
        shared.rows = rows;
    }

    /// Bytes that redraw this terminal's state on a fresh one of the same size.
    pub fn seed(&self) -> Vec<u8> {
        seed::serialize_full(
            &self.term,
            seed::Extras {
                main_screen: self.main_screen.as_ref(),
                region: self.region,
                title: self.title.as_deref(),
            },
        )
    }

    /// The screen (and with `history`, the scrollback above it) as plain lines
    /// joined with `\n`, trailing spaces and blank lines trimmed.
    pub fn text(&self, history: bool) -> String {
        let grid = self.term.grid();
        let first = if history {
            grid.topmost_line()
        } else {
            Line(0)
        };
        let mut lines: Vec<String> = Vec::new();
        let mut line = first;
        while line <= grid.bottommost_line() {
            let row = &grid[line];
            let mut text = String::new();
            for col in 0..grid.columns() {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                text.push(cell.c);
                for z in cell.zerowidth().unwrap_or(&[]) {
                    text.push(*z);
                }
            }
            lines.push(text.trim_end_matches(' ').to_owned());
            line += 1;
        }
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines.join("\n")
    }

    /// Undoes modes a crashed full-screen program may have left on: leaves the
    /// alternate screen, turns off mouse reporting, bracketed paste, focus
    /// reporting, application cursor keys and keypad, and shows the cursor.
    pub fn reset_modes(&mut self) {
        // Drop any half-parsed sequence so the reset bytes are not swallowed by it.
        self.processor = Processor::default();
        let mut reset = Vec::new();
        if self.in_alt_screen() {
            reset.extend_from_slice(b"\x1b[?1049l");
        }
        reset.extend_from_slice(
            b"\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?1004l\x1b[?2004l\x1b[?1l\x1b>\x1b[?25h",
        );
        self.advance(&reset);
        // Anything the emulator wrote in answer to our own sequences is not wanted.
        self.collect();
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The emulator and, while the alternate screen is up, the saved main screen.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn emulator(&self) -> (&Term<Listener>, Option<&Grid<Cell>>) {
        (&self.term, self.main_screen.as_ref())
    }

    #[cfg(test)]
    pub(crate) fn cursor(&self) -> alacritty_terminal::index::Point {
        self.term.grid().cursor.point
    }

    #[cfg(test)]
    pub(crate) fn cell(&self, line: Line, col: Column) -> alacritty_terminal::term::cell::Cell {
        self.term.grid()[line][col].clone()
    }

    #[cfg(test)]
    pub(crate) fn mode(&self) -> TermMode {
        *self.term.mode()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(b: &[u8]) -> String {
        String::from_utf8_lossy(b).into_owned()
    }

    #[test]
    fn answers_cursor_position_query() {
        let mut t = Terminal::new(80, 24, 100);
        let fed = t.feed(b"abc\x1b[6n");
        assert_eq!(s(&fed.replies), "\x1b[1;4R");
        assert_eq!(s(&fed.forward), "abc");
    }

    #[test]
    fn answers_cursor_position_query_split_across_feeds() {
        let mut t = Terminal::new(80, 24, 100);
        let mut replies = Vec::new();
        let mut forward = Vec::new();
        for chunk in [&b"abc\x1b"[..], b"[", b"6", b"n"] {
            let fed = t.feed(chunk);
            replies.extend(fed.replies);
            forward.extend(fed.forward);
        }
        assert_eq!(s(&replies), "\x1b[1;4R");
        assert_eq!(s(&forward), "abc");
    }

    #[test]
    fn answers_device_attributes() {
        let mut t = Terminal::new(80, 24, 100);
        let fed = t.feed(b"\x1b[c");
        assert!(!fed.replies.is_empty());
        assert!(fed.replies.starts_with(b"\x1b[?"));
    }

    #[test]
    fn answers_background_colour_query() {
        let mut t = Terminal::new(80, 24, 100);
        let fed = t.feed(b"\x1b]11;?\x07");
        assert!(
            s(&fed.replies).contains("rgb:1e1e/1e1e/1e1e"),
            "{:?}",
            s(&fed.replies)
        );
    }

    #[test]
    fn answers_foreground_and_indexed_colour_queries() {
        let mut t = Terminal::new(80, 24, 100);
        let fed = t.feed(b"\x1b]10;?\x1b\\\x1b]4;1;?\x07");
        let r = s(&fed.replies);
        assert!(r.contains("\x1b]10;rgb:d4d4/d4d4/d4d4\x1b\\"), "{r:?}");
        assert!(r.contains("\x1b]4;1;rgb:cdcd/0000/0000\x07"), "{r:?}");
    }

    #[test]
    fn answers_text_area_size_query() {
        let mut t = Terminal::new(80, 24, 100);
        let fed = t.feed(b"\x1b[14t");
        assert_eq!(s(&fed.replies), "\x1b[4;384;640t");
    }

    #[test]
    fn does_not_advertise_kitty_keyboard() {
        let mut t = Terminal::new(80, 24, 100);
        let fed = t.feed(b"\x1b[?u");
        assert!(fed.replies.is_empty());
    }

    #[test]
    fn text_shows_screen() {
        let mut t = Terminal::new(80, 24, 100);
        t.feed(b"hello\r\nworld");
        assert_eq!(t.text(false), "hello\nworld");
    }

    #[test]
    fn text_can_include_history() {
        let mut t = Terminal::new(10, 2, 100);
        t.feed(b"one\r\ntwo\r\nthree");
        assert_eq!(t.text(false), "two\nthree");
        assert_eq!(t.text(true), "one\ntwo\nthree");
    }

    #[test]
    fn title_is_tracked() {
        let mut t = Terminal::new(80, 24, 100);
        assert_eq!(t.title(), None);
        t.feed(b"\x1b]2;Claude\x07");
        assert_eq!(t.title(), Some("Claude"));
    }

    #[test]
    fn reset_modes_leaves_alt_screen() {
        let mut t = Terminal::new(80, 24, 100);
        t.feed(b"\x1b[?1049hX");
        assert!(t.text(false).contains('X'));
        t.reset_modes();
        assert!(!t.text(false).contains('X'));
    }

    #[test]
    fn reset_modes_clears_input_modes_and_shows_cursor() {
        let mut t = Terminal::new(80, 24, 100);
        t.feed(b"\x1b[?1000h\x1b[?2004h\x1b[?1h\x1b=\x1b[?25l");
        t.reset_modes();
        let seed = s(&t.seed());
        assert!(!seed.contains("?25l"));
        let mut other = Terminal::new(80, 24, 100);
        other.feed(&t.seed());
        assert_eq!(other.text(false), t.text(false));
    }

    #[test]
    fn synchronized_update_is_not_held_back() {
        let mut t = Terminal::new(80, 24, 100);
        t.feed(b"\x1b[?2026hX");
        assert_eq!(t.text(false), "X");
    }

    #[test]
    fn query_inside_synchronized_update_is_answered() {
        let mut t = Terminal::new(80, 24, 100);
        let fed = t.feed(b"\x1b[?2026h\x1b[6n");
        assert_eq!(s(&fed.replies), "\x1b[1;1R");
    }

    #[test]
    fn reset_modes_works_after_an_unfinished_synchronized_update() {
        let mut t = Terminal::new(80, 24, 100);
        t.feed(b"main\x1b[?2026h\x1b[?1049hX");
        assert!(t.mode().contains(TermMode::ALT_SCREEN));
        t.reset_modes();
        assert!(!t.mode().contains(TermMode::ALT_SCREEN));
        assert_eq!(t.text(false), "main");
    }

    fn restored(original: &Terminal, cols: u16, rows: u16) -> Terminal {
        let mut t = Terminal::new(cols, rows, 100);
        t.feed(&original.seed());
        t
    }

    #[test]
    fn seed_keeps_main_screen_with_combined_private_modes() {
        let mut t = Terminal::new(20, 6, 100);
        t.feed(b"main\x1b[?2004;1049halt");
        let mut b = restored(&t, 20, 6);
        assert!(b.mode().contains(TermMode::ALT_SCREEN));
        b.feed(b"\x1b[?1049l");
        assert_eq!(b.text(false), "main");
    }

    #[test]
    fn seed_keeps_main_screen_when_switch_is_split_inside_a_sync_block() {
        let mut t = Terminal::new(20, 6, 100);
        t.feed(b"main\x1b[?2026h\x1b[?10");
        t.feed(b"49hxyz\x1b[?2026l");
        let mut b = restored(&t, 20, 6);
        b.feed(b"\x1b[?1049l");
        assert_eq!(b.text(false), "main");
    }

    #[test]
    fn seed_after_resize_in_alt_screen_matches_resized_main_screen() {
        let mut t = Terminal::new(20, 6, 100);
        t.feed(b"first line that is long\r\nsecond\r\n\x1b[?1049halt");
        t.resize(10, 4);
        let mut b = restored(&t, 10, 4);
        t.feed(b"\x1b[?1049l");
        b.feed(b"\x1b[?1049l");
        assert_eq!(b.text(false), t.text(false));
        assert!(b.text(false).contains("second"));
    }

    #[test]
    fn hooked_matches_a_bare_term() {
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::term::test::TermSize;
        use alacritty_terminal::vte::ansi::Processor as Plain;
        let stream: &[u8] = b"plain text\r\n\x1b[1;31mred bold\x1b[0m \x1b[4munder\x1b[24m \
            \x1b[38;5;99mx\x1b[48;2;1;2;3my\x1b[0m\r\n\x1b[3;7H\x1b[1Jcleared\x1b[K\x1b[2K\
            \x1b[2;5r\x1b[5;1H\n\n\n\x1b[Mxx\x1b[L\x1b[S\x1b[T\x1b[r\tA\tB\x1bH\x1b[Ig\x1b[Z\
            \x1b[10;10Hmid\x1b[2J\x1b[H\xe6\x97\xa5\xe6\x9c\xac\x1b[1Cz\x1b[?7l\x1b[?7h\
            \x1b[4h\x1b[4lins\x1b[2@\x1b[3P\x1b[3X\x1b]0;a title\x07\x1b]2;two\x1b\\\
            \x1b]8;;http://example.com\x07link\x1b]8;;\x07\x1b[?25l\x1b[?25h\x1b[?1h\x1b=\
            \x1b[?1000h\x1b[?1006h\x1b[?2004h\x1b(0lqk\x1b(B\x1b7\x1b[5;5Hsaved\x1b8\
            \x1b[?1049hALT\r\n\x1b[2;2Hz\x1b[?1049lback\x1b[?1049h\x1b[31malt again\
            \x1b[?1049l\x1b[6n\x1b[c\x1b]11;?\x07\x1b[0m\r\n\r\n\r\n\r\n\r\n\r\nscroll\r\n";
        let mut a = Terminal::new(20, 8, 50);
        a.feed(stream);
        let mut term = Term::new(
            Config {
                scrolling_history: 50,
                ..Config::default()
            },
            &TermSize::new(20, 8),
            VoidListener,
        );
        let mut p: Plain = Plain::default();
        p.advance(&mut term, stream);
        let (ga, gb) = (a.term.grid(), term.grid());
        assert_eq!(ga.cursor.point, gb.cursor.point);
        assert_eq!(a.term.mode(), term.mode());
        assert_eq!(ga.history_size(), gb.history_size());
        let mut line = ga.topmost_line();
        while line <= ga.bottommost_line() {
            for c in 0..20 {
                let (x, y) = (&ga[line][Column(c)], &gb[line][Column(c)]);
                assert_eq!(
                    (x.c, x.fg, x.bg, x.flags, x.zerowidth().map(|z| z.to_vec())),
                    (y.c, y.fg, y.bg, y.flags, y.zerowidth().map(|z| z.to_vec())),
                    "line {line:?} col {c}"
                );
            }
            line += 1;
        }
        assert_eq!(a.title(), Some("two"));
    }

    #[test]
    fn answers_xtversion() {
        let mut t = Terminal::new(80, 24, 100);
        let fed = t.feed(b"a\x1b[>0qb");
        assert_eq!(
            s(&fed.replies),
            format!("\x1bP>|msd {}\x1b\\", crate::VERSION)
        );
        assert_eq!(s(&fed.forward), "ab");
        assert_eq!(
            s(&t.feed(b"\x1b[>q").replies),
            format!("\x1bP>|msd {}\x1b\\", crate::VERSION)
        );
    }

    #[test]
    fn answers_private_cursor_position() {
        let mut t = Terminal::new(80, 24, 100);
        let fed = t.feed(b"ab\r\ncd\x1b[?6nXYZ");
        // Answered at the query's position, not after the rest of the chunk.
        assert_eq!(s(&fed.replies), "\x1b[?2;3R");
    }

    #[test]
    fn answers_cell_size_in_pixels() {
        let mut t = Terminal::new(80, 24, 100);
        assert_eq!(s(&t.feed(b"\x1b[16t").replies), "\x1b[6;16;8t");
    }

    #[test]
    fn answers_tertiary_device_attributes() {
        let mut t = Terminal::new(80, 24, 100);
        assert_eq!(s(&t.feed(b"\x1b[=c").replies), "\x1bP!|00000000\x1b\\");
    }

    #[test]
    fn answers_decrqss_as_invalid() {
        let mut t = Terminal::new(80, 24, 100);
        assert_eq!(s(&t.feed(b"\x1bP$qm\x1b\\").replies), "\x1bP0$r\x1b\\");
        assert_eq!(s(&t.feed(b"\x1bP$q").replies), "");
        assert_eq!(s(&t.feed(b"m\x1b\\").replies), "\x1bP0$r\x1b\\");
    }

    #[test]
    fn answered_queries_are_answered_once() {
        let mut t = Terminal::new(80, 24, 100);
        assert_eq!(s(&t.feed(b"\x1b[5n").replies), "\x1b[0n");
        assert_eq!(s(&t.feed(b"\x1b[>c").replies).matches("\x1b[>").count(), 1);
        assert_eq!(
            t.feed(b"\x1b[?2004$p")
                .replies
                .iter()
                .filter(|b| **b == b'R')
                .count(),
            0
        );
    }
}
