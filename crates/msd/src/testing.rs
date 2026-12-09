//! Screen snapshots and round-trip comparison, for proving the seed restores a terminal.
//!
//! A [`Snapshot`] holds everything the seed promises to reproduce. Anything it
//! leaves out (tab stops, character sets, keyboard modes beyond the ones in
//! [`Modes`], the saved cursor of the main screen while the alternate screen is
//! down, the pending-wrap state at the right margin, and blink, which the
//! emulator does not keep) is a known exclusion of the seed.

use crate::seed::is_orphan_wide;
use crate::terminal::Terminal;
use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};

const SCROLLBACK: usize = 10_000;

#[derive(Debug, PartialEq)]
pub struct Snapshot {
    pub history: Vec<Row>,
    pub screen: Vec<Row>,
    pub alt: Option<Vec<Row>>,
    pub cursor: CursorState,
    pub modes: Modes,
    pub title: Option<String>,
}

/// One grid row with trailing default blanks trimmed.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub cells: Vec<CellState>,
    pub wrapped: bool,
}

#[derive(Debug, PartialEq)]
pub struct CellState {
    pub c: char,
    pub zerowidth: Vec<char>,
    pub fg: String,
    pub bg: String,
    /// The emulator's flag bits, minus `WRAPLINE` (kept in [`Row::wrapped`]) and the wide-char spacers.
    pub flags: u32,
    pub underline_color: Option<String>,
    pub hyperlink: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct CursorState {
    pub line: i32,
    pub col: usize,
    pub visible: bool,
    pub shape: String,
    /// The cursor is on the last column and the next character wraps first.
    pub pending_wrap: bool,
    /// The pen: what new text, erases and scrolls are drawn with.
    pub template: CellState,
}

#[derive(Debug, PartialEq)]
pub struct Modes {
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub bracketed_paste: bool,
    /// `off`, `click`, `drag` or `motion`.
    pub mouse: String,
    pub sgr_mouse: bool,
    pub focus: bool,
    pub alt_screen: bool,
    pub origin: bool,
    pub autowrap: bool,
}

const IGNORED_FLAGS: Flags = Flags::WRAPLINE
    .union(Flags::WIDE_CHAR_SPACER)
    .union(Flags::LEADING_WIDE_CHAR_SPACER);

impl CellState {
    fn of(cell: &Cell) -> Self {
        // A spacer is the empty half of a wide character; nothing draws it, and a
        // wide character cut in two can leave one behind with stale attributes.
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            return Self::of(&Cell::default());
        }
        Self {
            // A tab over blank cells leaves a `\t` in the first one, which is a space to the eye.
            c: if cell.c == '\t' { ' ' } else { cell.c },
            zerowidth: cell.zerowidth().map(<[char]>::to_vec).unwrap_or_default(),
            fg: format!("{:?}", cell.fg),
            bg: format!("{:?}", cell.bg),
            flags: (cell.flags & !IGNORED_FLAGS).bits() as u32,
            underline_color: cell.underline_color().map(|c| format!("{c:?}")),
            hyperlink: cell
                .hyperlink()
                .map(|h| format!("id={} uri={}", h.id(), h.uri())),
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::of(&Cell::default())
    }
}

/// The rows `from..to` of `grid`. A wrap flag on the grid's last row has no row to continue
/// into (scrolling can strand one there), so it does not count.
fn rows(grid: &Grid<Cell>, from: i32, to: i32) -> Vec<Row> {
    let last_row = grid.bottommost_line().0;
    (from..to)
        .map(|line| {
            let row = &grid[Line(line)];
            let columns = grid.columns();
            let mut cells: Vec<CellState> = (0..columns)
                .map(|col| {
                    if is_orphan_wide(row, col, columns) {
                        CellState::of(&Cell::default())
                    } else {
                        CellState::of(&row[Column(col)])
                    }
                })
                .collect();
            while cells.last().is_some_and(CellState::is_default) {
                cells.pop();
            }
            Row {
                cells,
                wrapped: line != last_row
                    && row[Column(columns - 1)].flags.contains(Flags::WRAPLINE),
            }
        })
        .collect()
}

impl Snapshot {
    pub fn of(t: &Terminal) -> Snapshot {
        let (term, main) = t.emulator();
        let mode = *term.mode();
        let alt_up = mode.contains(TermMode::ALT_SCREEN);
        // While the alternate screen is up the emulator hides the main grid;
        // the terminal keeps a copy of it.
        let base = match (alt_up, main) {
            (true, Some(main)) => main,
            _ => term.grid(),
        };
        let history = rows(base, -(base.history_size() as i32), 0);
        let screen = rows(base, 0, base.screen_lines() as i32);
        let alt = alt_up.then(|| {
            let grid = term.grid();
            rows(grid, 0, grid.screen_lines() as i32)
        });
        let point = term.grid().cursor.point;
        let mouse = if mode.contains(TermMode::MOUSE_MOTION) {
            "motion"
        } else if mode.contains(TermMode::MOUSE_DRAG) {
            "drag"
        } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
            "click"
        } else {
            "off"
        };
        Snapshot {
            history,
            screen,
            alt,
            cursor: CursorState {
                line: point.line.0,
                col: point.column.0,
                visible: mode.contains(TermMode::SHOW_CURSOR),
                shape: format!("{:?}", term.cursor_style()),
                pending_wrap: term.grid().cursor.input_needs_wrap,
                template: CellState::of(&term.grid().cursor.template),
            },
            modes: Modes {
                app_cursor: mode.contains(TermMode::APP_CURSOR),
                app_keypad: mode.contains(TermMode::APP_KEYPAD),
                bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
                mouse: mouse.to_owned(),
                sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
                focus: mode.contains(TermMode::FOCUS_IN_OUT),
                alt_screen: alt_up,
                origin: mode.contains(TermMode::ORIGIN),
                autowrap: mode.contains(TermMode::LINE_WRAP),
            },
            // An empty title shows the same as none: the seed clears a title this way.
            title: t.title().filter(|t| !t.is_empty()).map(str::to_owned),
        }
    }
}

/// Feeds `chunks` to a terminal, then the seed of that terminal to a fresh one.
pub fn round_trip_terminals(chunks: &[&[u8]], cols: u16, rows: u16) -> (Terminal, Terminal) {
    let mut a = Terminal::new(cols, rows, SCROLLBACK);
    for chunk in chunks {
        a.feed(chunk);
    }
    let mut b = Terminal::new(cols, rows, SCROLLBACK);
    b.feed(&a.seed());
    (a, b)
}

/// Feeds `chunks` to a terminal (A), then A's seed to a fresh one (B).
pub fn round_trip_chunks(chunks: &[&[u8]], cols: u16, rows: u16) -> (Snapshot, Snapshot) {
    let (a, b) = round_trip_terminals(chunks, cols, rows);
    (Snapshot::of(&a), Snapshot::of(&b))
}

/// Feeds `input` to a terminal (A), then A's seed to a fresh one (B).
pub fn round_trip(input: &[u8], cols: u16, rows: u16) -> (Snapshot, Snapshot) {
    round_trip_chunks(&[input], cols, rows)
}

/// Text fed to both terminals after the seed: if the seed left the cursor or pen wrong, the
/// two screens drift apart as soon as something is written, erased or scrolled.
const CONTINUATIONS: &[&[u8]] = &[
    "Zé\u{301}".as_bytes(),
    b"\r\n",
    b"\x1b[K",
    b"\x1b[S",
    b"abc\x1b[2K",
    b"\x1b[T\x1b[L\x1b[M",
    b"\x1b[3X\x1b[2@wxyz\r\n\r\n",
    "日本 end\r\n".as_bytes(),
];

/// Like [`round_trip_chunks`], then feeds both sides the same continuations and compares
/// after each. Returns the first difference, tagged with where it showed up.
pub fn round_trip_continued(chunks: &[&[u8]], cols: u16, rows: u16) -> Option<String> {
    round_trip_continued_report(chunks, cols, rows).0
}

/// [`round_trip_continued`], plus whether the continuations were skipped because the screen
/// holds a state the seed cannot rebuild (see [`has_unreproducible_state`]).
pub fn round_trip_continued_report(
    chunks: &[&[u8]],
    cols: u16,
    rows: u16,
) -> (Option<String>, bool) {
    let (mut a, mut b) = round_trip_terminals(chunks, cols, rows);
    if let Some(d) = first_difference(&Snapshot::of(&a), &Snapshot::of(&b)) {
        return (Some(d), false);
    }
    if has_unreproducible_state(&a) {
        return (None, true);
    }
    for (i, more) in CONTINUATIONS.iter().enumerate() {
        a.feed(more);
        b.feed(more);
        if let Some(d) = first_difference(&Snapshot::of(&a), &Snapshot::of(&b)) {
            return (
                Some(format!("after continuation {i} ({more:?}): {d}")),
                false,
            );
        }
    }
    (None, false)
}

/// States the emulator can reach but the seed cannot rebuild from outside: a wrap flag on the
/// last row and a wide character cut in half (its spacer or its body left alone). Only the
/// visible screen counts: scrollback is out of reach of anything fed afterwards.
fn has_unreproducible_state(t: &Terminal) -> bool {
    let (term, main) = t.emulator();
    let odd = |grid: &Grid<Cell>| {
        let columns = grid.columns();
        let last = &grid[grid.bottommost_line()];
        if last[Column(columns - 1)].flags.contains(Flags::WRAPLINE) {
            return true;
        }
        (0..grid.screen_lines() as i32).any(|line| {
            let row = &grid[Line(line)];
            (0..columns).any(|col| {
                let flags = row[Column(col)].flags;
                is_orphan_wide(row, col, columns)
                    || (flags.contains(Flags::WIDE_CHAR_SPACER)
                        && (col == 0 || !row[Column(col - 1)].flags.contains(Flags::WIDE_CHAR)))
            })
        })
    };
    odd(term.grid()) || main.is_some_and(odd)
}

fn cell_difference(a: &CellState, b: &CellState) -> Option<String> {
    if a.c != b.c {
        return Some(format!("char {:?} vs {:?}", a.c, b.c));
    }
    if a.zerowidth != b.zerowidth {
        return Some(format!("zerowidth {:?} vs {:?}", a.zerowidth, b.zerowidth));
    }
    if a.fg != b.fg {
        return Some(format!("fg {} vs {}", a.fg, b.fg));
    }
    if a.bg != b.bg {
        return Some(format!("bg {} vs {}", a.bg, b.bg));
    }
    if a.flags != b.flags {
        return Some(format!("flags {:#06x} vs {:#06x}", a.flags, b.flags));
    }
    if a.underline_color != b.underline_color {
        return Some(format!(
            "underline colour {:?} vs {:?}",
            a.underline_color, b.underline_color
        ));
    }
    if a.hyperlink != b.hyperlink {
        return Some(format!("hyperlink {:?} vs {:?}", a.hyperlink, b.hyperlink));
    }
    None
}

fn rows_difference(name: &str, a: &[Row], b: &[Row]) -> Option<String> {
    if a.len() != b.len() {
        return Some(format!("{name}: {} rows vs {} rows", a.len(), b.len()));
    }
    for (i, (ra, rb)) in a.iter().zip(b).enumerate() {
        if ra.wrapped != rb.wrapped {
            return Some(format!(
                "{name} row {i}: wrapped {} vs {}",
                ra.wrapped, rb.wrapped
            ));
        }
        for col in 0..ra.cells.len().max(rb.cells.len()) {
            let blank = CellState::of(&Cell::default());
            let (ca, cb) = (
                ra.cells.get(col).unwrap_or(&blank),
                rb.cells.get(col).unwrap_or(&blank),
            );
            if let Some(d) = cell_difference(ca, cb) {
                return Some(format!("{name} row {i} col {col}: {d}"));
            }
        }
    }
    None
}

/// A readable description of the first way `a` and `b` differ, or `None` if they match.
pub fn first_difference(a: &Snapshot, b: &Snapshot) -> Option<String> {
    if let Some(d) = rows_difference("history", &a.history, &b.history) {
        return Some(d);
    }
    if let Some(d) = rows_difference("screen", &a.screen, &b.screen) {
        return Some(d);
    }
    match (&a.alt, &b.alt) {
        (None, None) => {}
        (Some(x), Some(y)) => {
            if let Some(d) = rows_difference("alt", x, y) {
                return Some(d);
            }
        }
        _ => return Some("alt screen present in only one".to_owned()),
    }
    if a.cursor != b.cursor {
        if a.cursor.template != b.cursor.template {
            return Some(format!(
                "pen {:?} vs {:?}",
                a.cursor.template, b.cursor.template
            ));
        }
        return Some(format!("cursor {:?} vs {:?}", a.cursor, b.cursor));
    }
    if a.modes != b.modes {
        return Some(format!("modes {:?} vs {:?}", a.modes, b.modes));
    }
    if a.title != b.title {
        return Some(format!("title {:?} vs {:?}", a.title, b.title));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_input_gives_equal_snapshots() {
        let input = b"hello\r\n\x1b[1;31mred\x1b[0m\r\n";
        let mut a = Terminal::new(80, 24, 100);
        let mut b = Terminal::new(80, 24, 100);
        a.feed(input);
        b.feed(input);
        assert_eq!(first_difference(&Snapshot::of(&a), &Snapshot::of(&b)), None);
    }

    #[test]
    fn different_input_gives_a_readable_difference() {
        let mut a = Terminal::new(80, 24, 100);
        let mut b = Terminal::new(80, 24, 100);
        a.feed(b"ab");
        b.feed(b"a\x1b[31mb");
        let d = first_difference(&Snapshot::of(&a), &Snapshot::of(&b)).unwrap();
        assert!(d.starts_with("screen row 0 col 1: fg"), "{d}");
    }
}
