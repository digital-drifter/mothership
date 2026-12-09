//! Serializes an emulator's screen into bytes that redraw it on a fresh terminal.

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Grid, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use std::fmt::Write as _;

/// Leaves the alternate screen, resets the pen, region and wrapping, and clears
/// the screen and scrollback, so the seed lands on a known state whatever the
/// client was showing.
const RESET: &str = "\x1b[?1049l\x1b[0m\x1b]8;;\x1b\\\x1b[?6l\x1b[r\x1b[?7h\x1b[H\x1b[2J\x1b[3J";

/// What a seed needs that the emulator does not expose.
#[derive(Default, Clone, Copy)]
pub struct Extras<'a> {
    /// While the alternate screen is up: the main screen (with its history) as it was when the
    /// alternate screen was entered, painted first so leaving the alternate screen shows it again.
    pub main_screen: Option<&'a Grid<Cell>>,
    /// The scrolling region as 0-based `(first, last)` lines, when it is not the whole screen.
    pub region: Option<(usize, usize)>,
    /// The window title.
    pub title: Option<&'a str>,
}

/// Bytes that redraw `term` on a client of the same size: scrollback, screen, cursor, modes and
/// title. See [`serialize_full`].
pub fn serialize<L: EventListener>(term: &Term<L>) -> Vec<u8> {
    serialize_full(term, Extras::default())
}

/// Like [`serialize`], but when the alternate screen is up, `main_screen` (from
/// the grid saved when it was entered) is painted first so leaving the alternate screen shows it again.
pub fn serialize_with_main<L: EventListener>(
    term: &Term<L>,
    main_screen: Option<&Grid<Cell>>,
) -> Vec<u8> {
    serialize_full(
        term,
        Extras {
            main_screen,
            ..Extras::default()
        },
    )
}

/// The full seed, in this order:
///
/// 1. A reset.
/// 2. The scrollback and screen of the main screen as one stream of lines from the top, so the
///    receiving terminal scrolls the early lines into its own scrollback. Rows that wrapped are
///    not broken, and each cell's style is written as a difference from the one before it.
/// 3. With the alternate screen up: the main screen's cursor, `?1049h` (which saves it), then the
///    alternate screen from home.
/// 4. Scroll region and origin mode (before the cursor, since origin mode makes cursor
///    positions relative to the region), auto-wrap, the cursor, then the other modes, cursor
///    shape and title. A cursor owing a wrap at the right margin is restored by drawing its
///    cell again, and the pen the program left (attributes, open hyperlink) is set last.
///
/// Known exclusions, which the seed does not restore and the round-trip comparison ignores:
/// - tab stops (the client's defaults apply);
/// - character sets G0 to G3 and the active one;
/// - keyboard modes other than application cursor and keypad (kitty keyboard, modifyOtherKeys);
/// - the saved cursor (DECSC) of the screen being drawn: the seed overwrites it when the cursor owes
///   a wrap on a row that wraps (it saves and restores the cursor to set that wrap flag); the
///   main screen's saved cursor while the alternate screen is up is set by `?1049h` and is kept;
/// - blink, which the emulator does not keep;
/// - origin mode with a saved cursor restored outside the region (rare): the seed carries the
///   cursor across `?6h` with DECSC/DECRC, which xterm.js also restores origin mode from, so
///   there the cursor is right but origin mode ends up off;
/// - a wrap flag on the last row and wide characters cut in half (hidden state with no way in);
/// - mouse encodings other than SGR, alternate scroll mode and insert mode.
pub fn serialize_full<L: EventListener>(term: &Term<L>, extras: Extras<'_>) -> Vec<u8> {
    let mut out = String::from(RESET);
    let mode = *term.mode();
    let alt = mode.contains(TermMode::ALT_SCREEN);
    if alt {
        if let Some(main) = extras.main_screen {
            paint_grid(main, &mut out);
            let cursor = main.cursor.point;
            let _ = write!(out, "\x1b[{};{}H", cursor.line.0 + 1, cursor.column.0 + 1);
        }
        out.push_str("\x1b[?1049h\x1b[H");
    }
    paint_grid(term.grid(), &mut out);

    let origin = mode.contains(TermMode::ORIGIN);
    let grid = term.grid();
    let cursor = grid.cursor.point;
    let (line, column) = (cursor.line.0, cursor.column.0);
    let (top, bottom) = extras
        .region
        .map_or((0, i32::MAX), |(f, l)| (f as i32, l as i32));
    // The cursor owes a wrap when it sits on the last column after a character was drawn there.
    // A cursor move cancels that, so draw that cell again (writing it leaves the wrap owed). It
    // is the cursor's cell, or the one before it when the cursor is on a wide character's spacer.
    let pending = grid.cursor.input_needs_wrap;
    let redraw = pending.then(|| {
        let row = &grid[cursor.line];
        let mut last = grid.columns() - 1;
        if last > 0 && row[Column(last)].flags.contains(Flags::WIDE_CHAR_SPACER) {
            last -= 1;
        }
        (last, &row[Column(last)])
    });
    let column = redraw.map_or(column, |(last, _)| last);
    // The receiving terminal's pen is plain here: paint_grid leaves it that way.
    let mut pen = Pen::default();
    // Drawing the cursor's cell again replaces its flags, so on a row that wraps into the next
    // one the wrap would be lost. Owe the wrap, save the cursor, let the next character wrap
    // (which sets the flag) by drawing the next row's first cell again, then restore the cursor
    // (which brings the owed wrap back) after the region and origin mode are set. It happens
    // before the region is set so the wrap cannot scroll, and with origin mode on over the whole
    // screen so the saved cursor keeps that mode where it is restored too. The last row is never
    // a wrapped row (a wrap flag there is not restorable), so there is always a next row.
    let rewrap = redraw.is_some_and(|(_, _)| {
        grid[cursor.line][Column(grid.columns() - 1)]
            .flags
            .contains(Flags::WRAPLINE)
            && (cursor.line.0 as usize) + 1 < grid.screen_lines()
    });
    if let (true, Some((_, cell))) = (rewrap, redraw) {
        if origin {
            out.push_str("\x1b[?6h");
        }
        let _ = write!(out, "\x1b[{};{}H", line + 1, column + 1);
        pen.set(cell, &mut out);
        out.push(if cell.c == '\t' { ' ' } else { cell.c });
        for z in cell.zerowidth().unwrap_or(&[]) {
            out.push(*z);
        }
        pen.set(&grid.cursor.template, &mut out);
        out.push_str("\x1b7");
        let next = &grid[Line(line + 1)][Column(0)];
        let mut scratch = pen.clone();
        let orphan = next.flags.contains(Flags::WIDE_CHAR_SPACER)
            || is_orphan_wide(&grid[Line(line + 1)], 0, grid.columns());
        if orphan || next.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
            scratch.set(&Cell::default(), &mut out);
            out.push(' ');
        } else {
            scratch.set(next, &mut out);
            out.push(if next.c == '\t' { ' ' } else { next.c });
            for z in next.zerowidth().unwrap_or(&[]) {
                out.push(*z);
            }
        }
    }
    if let Some((first, last)) = extras.region {
        // A one-line or empty region (left by clamping at the last line) is refused as written, but a
        // bottom past the screen is clamped before the check.
        let bottom = if first >= last { first + 2 } else { last + 1 };
        let _ = write!(out, "\x1b[{};{bottom}r", first + 1);
    }
    let outside = origin && !(top..=bottom).contains(&line);
    if rewrap {
        if origin {
            out.push_str("\x1b[?6h");
        }
        out.push_str("\x1b8");
    } else {
        if outside {
            // Restoring a saved cursor can leave it outside the region with origin mode on, a spot
            // no cursor-position sequence reaches. Go there with origin mode off and carry it across
            // the switch (which homes the cursor) with save and restore.
            let _ = write!(out, "\x1b[{};{}H", line + 1, column + 1);
        } else if origin {
            let _ = write!(out, "\x1b[?6h\x1b[{};{}H", line - top + 1, column + 1);
        } else {
            let _ = write!(out, "\x1b[{};{}H", line + 1, column + 1);
        }
        if let Some((_, cell)) = redraw {
            pen.set(cell, &mut out);
            out.push(if cell.c == '\t' { ' ' } else { cell.c });
            for z in cell.zerowidth().unwrap_or(&[]) {
                out.push(*z);
            }
        }
        if outside {
            out.push_str("\x1b7\x1b[?6h\x1b8");
        }
    }
    if !mode.contains(TermMode::LINE_WRAP) {
        out.push_str("\x1b[?7l");
    }

    fn flag<'a>(mode: TermMode, bit: TermMode, on: &'a str, off: &'a str) -> &'a str {
        if mode.contains(bit) { on } else { off }
    }
    let flag = |bit, on, off| flag(mode, bit, on, off);
    out.push_str(flag(TermMode::APP_CURSOR, "\x1b[?1h", "\x1b[?1l"));
    out.push_str(flag(TermMode::APP_KEYPAD, "\x1b=", "\x1b>"));
    out.push_str(flag(
        TermMode::BRACKETED_PASTE,
        "\x1b[?2004h",
        "\x1b[?2004l",
    ));
    // xterm and xterm.js drop the mouse protocol on any of these three being turned off, so
    // all are turned off first and only the strongest active one is turned back on.
    out.push_str("\x1b[?1000l\x1b[?1002l\x1b[?1003l");
    if mode.contains(TermMode::MOUSE_MOTION) {
        out.push_str("\x1b[?1003h");
    } else if mode.contains(TermMode::MOUSE_DRAG) {
        out.push_str("\x1b[?1002h");
    } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
        out.push_str("\x1b[?1000h");
    }
    out.push_str(flag(TermMode::SGR_MOUSE, "\x1b[?1006h", "\x1b[?1006l"));
    out.push_str(flag(TermMode::FOCUS_IN_OUT, "\x1b[?1004h", "\x1b[?1004l"));

    let style = term.cursor_style();
    let shape = match (style.shape, style.blinking) {
        (CursorShape::Underline, true) => 3,
        (CursorShape::Underline, false) => 4,
        (CursorShape::Beam, true) => 5,
        (CursorShape::Beam, false) => 6,
        (_, true) => 1,
        (_, false) => 2,
    };
    let _ = write!(out, "\x1b[{shape} q");

    // The seed may land in a terminal that already shows this session (a respawn re-sends
    // it), so it must say what the title and cursor visibility are, not only when they differ
    // from a fresh terminal. An empty title clears whatever an earlier program set.
    let title: String = extras
        .title
        .unwrap_or_default()
        .chars()
        // A title is data: keep control characters out so it cannot end its own sequence.
        .filter(|c| !c.is_control())
        .collect();
    let _ = write!(out, "\x1b]2;{title}\x1b\\");
    out.push_str(flag(TermMode::SHOW_CURSOR, "\x1b[?25h", "\x1b[?25l"));
    // Last, so later writes, erases and scrolls draw with the pen the program left.
    pen.set(&grid.cursor.template, &mut out);
    out.into_bytes()
}

/// A cell that draws nothing: a default-coloured space with no attributes.
fn is_blank(cell: &Cell) -> bool {
    cell.c == ' '
        && cell.fg == Color::Named(NamedColor::Foreground)
        && cell.bg == Color::Named(NamedColor::Background)
        && (cell.flags & !Flags::WRAPLINE).is_empty()
        && cell.extra.is_none()
}

/// A grid's history and screen as one stream of lines, starting at the cursor's current
/// position (home) and ending on the grid's last row without a line break.
fn paint_grid(grid: &Grid<Cell>, out: &mut String) {
    let columns = grid.columns();
    let last_line = grid.bottommost_line().0;
    let default_bg = Color::Named(NamedColor::Background);
    let mut pen = Pen::default();
    let mut continuation = false;
    for line in grid.topmost_line().0..=last_line {
        let row = &grid[Line(line)];
        let wrapped = row[Column(columns - 1)].flags.contains(Flags::WRAPLINE);
        // A wrapped row is full: its blank tail is real content, not erased space.
        let mut end = columns;
        while !wrapped && end > 0 && is_blank(&row[Column(end - 1)]) {
            end -= 1;
        }
        if continuation && end == 0 {
            // The row above wrapped into this one, but nothing is left on it (the rest was
            // scrolled or erased away). A blank carries the wrap across.
            pen.reset(out);
            out.push(' ');
        }
        for col in 0..end {
            let cell = &row[Column(col)];
            // The emulator recreates a spacer when it draws a wide character, so skip those.
            // One left behind by a wide character cut in two is drawn as nothing, a blank cell.
            if is_orphan_wide(row, col, columns) {
                pen.set(&Cell::default(), out);
                out.push(' ');
                continue;
            }
            let is_spacer = cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
            if is_spacer {
                let real = if cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
                    // The emulator makes one when the wide character that follows on the next
                    // row does not fit; with anything else there, only a blank holds the wrap.
                    col + 1 == columns
                        && line < last_line
                        && grid[Line(line + 1)][Column(0)]
                            .flags
                            .contains(Flags::WIDE_CHAR)
                } else {
                    col > 0 && row[Column(col - 1)].flags.contains(Flags::WIDE_CHAR)
                };
                if !real {
                    pen.set(&Cell::default(), out);
                    out.push(' ');
                }
                continue;
            }
            pen.set(cell, out);
            // A tab over blank cells leaves a `\t` in the first one; as output it would move the cursor.
            out.push(if cell.c == '\t' { ' ' } else { cell.c });
            for z in cell.zerowidth().unwrap_or(&[]) {
                out.push(*z);
            }
        }
        // A row begun by wrapping at the bottom scrolls in, filled with the pen's background.
        // Erase what the cells did not overwrite.
        if continuation && end < columns && row[Column(0)].bg != default_bg {
            pen.reset(out);
            out.push_str("\x1b[K");
        }
        if line < last_line {
            if !wrapped {
                // New lines are filled with the pen's background, so lift the pen first.
                pen.reset(out);
                out.push_str("\r\n");
            }
        } else {
            pen.reset(out);
        }
        continuation = wrapped;
    }
}

/// A wide character with no spacer after it, which deleting cells from the middle of one leaves
/// behind. Drawn, it would take two columns and push the rest of the row along, so it counts as blank.
pub fn is_orphan_wide(row: &Row<Cell>, col: usize, columns: usize) -> bool {
    row[Column(col)].flags.contains(Flags::WIDE_CHAR)
        && (col + 1 >= columns || !row[Column(col + 1)].flags.contains(Flags::WIDE_CHAR_SPACER))
}

/// The attributes a cell is drawn with.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Attrs {
    fg: Color,
    bg: Color,
    flags: Flags,
    underline: Option<Color>,
}

const STYLE_FLAGS: Flags = Flags::BOLD
    .union(Flags::DIM)
    .union(Flags::ITALIC)
    .union(Flags::INVERSE)
    .union(Flags::HIDDEN)
    .union(Flags::STRIKEOUT)
    .union(Flags::ALL_UNDERLINES);

impl Default for Attrs {
    fn default() -> Self {
        Self {
            fg: Color::Named(NamedColor::Foreground),
            bg: Color::Named(NamedColor::Background),
            flags: Flags::empty(),
            underline: None,
        }
    }
}

impl Attrs {
    fn of(cell: &Cell) -> Self {
        Self {
            fg: cell.fg,
            bg: cell.bg,
            flags: cell.flags & STYLE_FLAGS,
            underline: cell.underline_color(),
        }
    }

    /// Writes the SGR that turns `self` into `to`: only what changes, or a reset
    /// and the full set when something turns off.
    fn write_change(&self, to: &Attrs, out: &mut String) {
        let mut removed = self.flags & !to.flags;
        if to.flags.intersects(Flags::ALL_UNDERLINES) {
            // Another underline style replaces this one.
            removed -= Flags::ALL_UNDERLINES;
        }
        let from = if removed.is_empty() {
            *self
        } else {
            out.push_str("\x1b[0m");
            Attrs::default()
        };
        let mut codes: Vec<String> = Vec::new();
        let added = to.flags & !from.flags;
        for (flag, code) in [
            (Flags::BOLD, "1"),
            (Flags::DIM, "2"),
            (Flags::ITALIC, "3"),
            (Flags::INVERSE, "7"),
            (Flags::HIDDEN, "8"),
            (Flags::STRIKEOUT, "9"),
        ] {
            if added.contains(flag) {
                codes.push(code.into());
            }
        }
        let underline = [
            (Flags::UNDERLINE, "4:1"),
            (Flags::DOUBLE_UNDERLINE, "4:2"),
            (Flags::UNDERCURL, "4:3"),
            (Flags::DOTTED_UNDERLINE, "4:4"),
            (Flags::DASHED_UNDERLINE, "4:5"),
        ];
        let style = |a: &Attrs| underline.iter().find(|(f, _)| a.flags.contains(*f));
        if let Some((_, code)) = style(to).filter(|s| style(&from).is_none_or(|f| f.0 != s.0)) {
            codes.push((*code).into());
        }
        if from.fg != to.fg {
            codes.push(colour_code(to.fg, 30, 90, 38, 39));
        }
        if from.bg != to.bg {
            codes.push(colour_code(to.bg, 40, 100, 48, 49));
        }
        if from.underline != to.underline {
            codes.push(match to.underline {
                None => "59".into(),
                Some(Color::Spec(rgb)) => format!("58:2::{}:{}:{}", rgb.r, rgb.g, rgb.b),
                Some(Color::Indexed(i)) => format!("58:5:{i}"),
                Some(Color::Named(named)) => format!("58:5:{}", palette_index(named).unwrap_or(7)),
            });
        }
        if !codes.is_empty() {
            let _ = write!(out, "\x1b[{}m", codes.join(";"));
        }
    }
}

/// The 0-15 palette slot of a named colour. The dim variants map onto the plain ones.
fn palette_index(named: NamedColor) -> Option<usize> {
    match named as usize {
        n @ 0..=15 => Some(n),
        n @ 259..=266 => Some(n - 259),
        _ => None, // Foreground, Background, Cursor and their variants: the defaults.
    }
}

fn colour_code(colour: Color, base: u32, bright: u32, extended: u32, default: u32) -> String {
    match colour {
        Color::Named(named) => match palette_index(named) {
            Some(i) if i < 8 => (base + i as u32).to_string(),
            Some(i) => (bright + i as u32 - 8).to_string(),
            None => default.to_string(),
        },
        Color::Indexed(i) => format!("{extended};5;{i}"),
        Color::Spec(rgb) => format!("{extended};2;{};{};{}", rgb.r, rgb.g, rgb.b),
    }
}

/// What the receiving terminal is currently drawing with.
#[derive(Default, Clone)]
struct Pen {
    attrs: Attrs,
    link: Option<Hyperlink>,
}

impl Pen {
    /// Writes whatever it takes for the next character to be drawn like `cell`.
    fn set(&mut self, cell: &Cell, out: &mut String) {
        let attrs = Attrs::of(cell);
        if attrs != self.attrs {
            self.attrs.write_change(&attrs, out);
            self.attrs = attrs;
        }
        if cell.extra.is_some() || self.link.is_some() {
            let link = cell.hyperlink();
            if link != self.link {
                match &link {
                    Some(h) => {
                        let _ = write!(out, "\x1b]8;id={};{}\x1b\\", h.id(), h.uri());
                    }
                    None => out.push_str("\x1b]8;;\x1b\\"),
                }
                self.link = link;
            }
        }
    }

    /// Back to plain text and no link.
    fn reset(&mut self, out: &mut String) {
        if self.link.take().is_some() {
            out.push_str("\x1b]8;;\x1b\\");
        }
        if self.attrs != Attrs::default() {
            out.push_str("\x1b[0m");
            self.attrs = Attrs::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::terminal::Terminal;
    use alacritty_terminal::index::{Column, Line};
    use alacritty_terminal::term::TermMode;
    use alacritty_terminal::term::cell::Flags;
    use alacritty_terminal::vte::ansi::{Color, Rgb};

    fn roundtrip(input: &[u8]) -> (Terminal, Terminal) {
        let mut a = Terminal::new(20, 6, 100);
        a.feed(input);
        let mut b = Terminal::new(20, 6, 100);
        b.feed(&a.seed());
        (a, b)
    }

    #[test]
    fn seed_restores_text_and_cursor() {
        let (a, b) = roundtrip(b"one\r\ntwo\r\nthr");
        assert_eq!(a.text(false), b.text(false));
        assert_eq!(b.text(false), "one\ntwo\nthr");
        let c = b.cursor();
        assert_eq!((c.line.0, c.column.0), (2, 3));
    }

    #[test]
    fn seed_restores_colours() {
        let (_, b) = roundtrip(b"\x1b[1;38;2;255;0;0mR\x1b[0m \x1b[48;5;21mB");
        let first = b.cell(Line(0), Column(0));
        assert!(first.flags.contains(Flags::BOLD));
        assert_eq!(first.fg, Color::Spec(Rgb { r: 255, g: 0, b: 0 }));
        let third = b.cell(Line(0), Column(2));
        assert_eq!(third.bg, Color::Indexed(21));
    }

    #[test]
    fn seed_restores_alternate_screen() {
        let (a, mut b) = roundtrip(b"main\x1b[?1049halt");
        assert!(b.mode().contains(TermMode::ALT_SCREEN));
        assert_eq!(a.text(false), b.text(false));
        // The cursor was at column 4 when "alt" was written.
        assert_eq!(b.text(false).trim(), "alt");
        b.feed(b"\x1b[?1049l");
        assert_eq!(b.text(false), "main");
    }

    #[test]
    fn seed_restores_alternate_screen_entered_mid_chunk() {
        let (_, mut b) = roundtrip(b"abc\x1b[?1049hxyz");
        b.feed(b"\x1b[?1049l");
        assert_eq!(b.text(false), "abc");
    }

    #[test]
    fn seed_restores_wide_chars() {
        let (a, b) = roundtrip("日本x".as_bytes());
        assert_eq!(a.text(false), b.text(false));
        assert_eq!(b.text(false), "日本x");
        assert_eq!(b.cursor().column.0, 5);
    }

    #[test]
    fn mouse_protocols_are_turned_off_before_the_active_one_is_turned_on() {
        // xterm and xterm.js treat any of ?1000l/?1002l/?1003l as "no mouse", so an "off"
        // written after the "on" would cancel it.
        let mut a = Terminal::new(20, 6, 100);
        a.feed(b"\x1b[?1000h\x1b[?1002h");
        let seed = String::from_utf8(a.seed()).unwrap();
        let on = seed.rfind("\x1b[?1002h").expect("drag turned on");
        for off in ["\x1b[?1000l", "\x1b[?1002l", "\x1b[?1003l"] {
            assert!(seed.rfind(off).unwrap() < on, "{off:?} comes after the on");
        }
        assert!(!seed.contains("\x1b[?1000h") && !seed.contains("\x1b[?1003h"));
        let mut quiet = Terminal::new(20, 6, 100);
        quiet.feed(b"x");
        assert!(
            !String::from_utf8(quiet.seed())
                .unwrap()
                .contains("h\x1b[?100")
        );
    }

    #[test]
    fn seed_keeps_hidden_cursor_hidden() {
        let (_, b) = roundtrip(b"hi\x1b[?25l");
        assert!(!b.mode().contains(TermMode::SHOW_CURSOR));
    }
}
