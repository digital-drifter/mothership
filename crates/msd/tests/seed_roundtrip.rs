//! The seed must restore everything a client can see: feed some output to a terminal,
//! feed that terminal's seed to a fresh one, and the two must match.

use msd::terminal::Terminal;
use msd::testing::{
    Snapshot, first_difference, round_trip, round_trip_chunks, round_trip_continued,
    round_trip_continued_report, round_trip_terminals,
};

fn assert_same(input: &[u8]) -> (Snapshot, Snapshot) {
    let (a, b) = round_trip(input, 80, 24);
    assert_eq!(first_difference(&a, &b), None);
    assert_eq!(round_trip_continued(&[input], 80, 24), None);
    (a, b)
}

fn numbered(n: usize) -> Vec<u8> {
    (1..=n)
        .flat_map(|i| format!("line {i}\r\n").into_bytes())
        .collect()
}

#[test]
fn history_is_restored() {
    let (a, b) = assert_same(&numbered(200));
    assert_eq!(a.history.len(), 177);
    assert_eq!(b.history.len(), 177);
}

#[test]
fn wrapped_lines_are_restored() {
    let line = "x".repeat(200);
    let (a, b) = assert_same(format!("{line}\r\n").as_bytes());
    let wrapped: Vec<bool> = a.screen.iter().take(3).map(|r| r.wrapped).collect();
    assert_eq!(wrapped, [true, true, false]);
    assert_eq!(a.screen[0].wrapped, b.screen[0].wrapped);
}

#[test]
fn wrapped_history_rows_with_blank_edges_are_restored() {
    // A row that wraps right after a space, a coloured background crossing the wrap,
    // and enough lines to push all of it into history.
    let mut input = Vec::new();
    for _ in 0..40 {
        input.extend_from_slice("y".repeat(79).as_bytes());
        input.extend_from_slice(b" \x1b[44mtail\x1b[0m\r\n");
    }
    assert_same(&input);
}

#[test]
fn all_sgr_attributes() {
    let input = concat!(
        "\x1b[1mbold\x1b[0m \x1b[2mdim\x1b[0m \x1b[3mital\x1b[0m \x1b[4munder\x1b[0m ",
        "\x1b[21mdouble\x1b[0m \x1b[4:3mcurl\x1b[0m \x1b[4:4mdot\x1b[0m \x1b[4:5mdash\x1b[0m ",
        "\x1b[7minv\x1b[0m \x1b[8mhid\x1b[0m \x1b[9mstrike\x1b[0m \x1b[5mblink\x1b[0m\r\n",
        "\x1b[31mred\x1b[0m \x1b[91mbrred\x1b[0m \x1b[38;5;200midx\x1b[0m \x1b[38;2;1;2;3mrgb\x1b[0m ",
        "\x1b[41mbgred\x1b[0m \x1b[101mbgbr\x1b[0m \x1b[48;5;21mbgidx\x1b[0m \x1b[48;2;9;8;7mbgrgb\x1b[0m\r\n",
        "\x1b[4;58:2::255:0:10mulrgb\x1b[0m \x1b[4;58:5:99mulidx\x1b[0m ",
        "\x1b[1;3;4:2;9;38;2;10;20;30;48;5;17;58:2::1:2:3mall\x1b[22mnobold\x1b[24mnoul\x1b[0m\r\n",
        "\x1b[1;4mab\x1b[4:3mc\x1b[22md\x1b[0m\x1b[44m   \x1b[0m\x1b[7m \x1b[0m\r\n",
    );
    let (a, _) = assert_same(input.as_bytes());
    // The comparison is only worth anything if the attributes landed in the first place.
    let flags: Vec<u32> = a.screen[0].cells.iter().map(|c| c.flags).collect();
    assert!(flags.iter().any(|f| f & 0x2 != 0), "bold missing");
    assert!(
        flags.iter().any(|f| f & 0x4000 != 0),
        "dashed underline missing"
    );
    assert!(
        a.screen[2]
            .cells
            .iter()
            .any(|c| c.underline_color.is_some())
    );
}

#[test]
fn hyperlinks() {
    assert_same(b"\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\ plain\r\n");
    assert_same(b"\x1b]8;id=a;https://a.example\x1b\\one\x1b]8;id=b;https://b.example\x1b\\two\x1b]8;;\x1b\\");
}

#[test]
fn alt_screen_with_history_underneath() {
    let mut input = numbered(100);
    input.extend_from_slice(b"prompt$ \x1b[?1049h");
    for row in 1..=24 {
        input.extend_from_slice(format!("\x1b[{row};1H\x1b[3{}malt row {row}", row % 8).as_bytes());
    }
    input.extend_from_slice(b"\x1b[0m\x1b[10;5H");
    let (a, _) = assert_same(&input);
    assert!(a.modes.alt_screen);
    assert_eq!((a.cursor.line, a.cursor.col), (9, 4));
    // Leaving the alternate screen on both must also match: main screen, history and cursor.
    let (mut ta, mut tb) = round_trip_terminals(&[&input], 80, 24);
    ta.feed(b"\x1b[?1049l");
    tb.feed(b"\x1b[?1049l");
    assert_eq!(
        first_difference(&Snapshot::of(&ta), &Snapshot::of(&tb)),
        None
    );
    assert_eq!(Snapshot::of(&ta).history.len(), 77);
}

#[test]
fn modes() {
    let (a, _) = assert_same(b"\x1b[?2004h\x1b[?1002h\x1b[?1006h\x1b[?1h\x1b[?1004h\x1b=text");
    assert!(a.modes.bracketed_paste && a.modes.sgr_mouse && a.modes.app_cursor && a.modes.focus);
    assert!(a.modes.app_keypad);
    assert_eq!(a.modes.mouse, "drag");
    assert_same(b"\x1b[?1000h\x1b[?1003h");
    assert_same(b"\x1b[?7l abc");
}

#[test]
fn scroll_region_and_origin() {
    let (a, _) = assert_same(b"top\x1b[5;20r\x1b[?6hinside\r\nmore");
    assert!(a.modes.origin);
    // Output after the seed must scroll within the same region on both.
    let (mut ta, mut tb) = round_trip_terminals(&[b"top\x1b[5;20r\x1b[?6hinside"], 80, 24);
    let more: Vec<u8> = (0..40)
        .flat_map(|i| format!("\r\nfill {i}").into_bytes())
        .collect();
    ta.feed(&more);
    tb.feed(&more);
    assert_eq!(
        first_difference(&Snapshot::of(&ta), &Snapshot::of(&tb)),
        None
    );
}

#[test]
fn cursor_hidden_and_shaped() {
    let (a, _) = assert_same(b"\x1b[?25l\x1b[5 qx");
    assert!(!a.cursor.visible);
    assert_same(b"\x1b[3 qx");
    assert_same(b"\x1b[6 qx");
}

#[test]
fn title() {
    let (a, b) = assert_same(b"\x1b]2;Claude Code\x07");
    assert_eq!(a.title.as_deref(), Some("Claude Code"));
    assert_eq!(b.title.as_deref(), Some("Claude Code"));
}

#[test]
fn title_with_control_characters_cannot_inject_sequences() {
    let (_, b) = round_trip(b"\x1b]2;a\x1b[31mb\x07", 80, 24);
    assert!(b.title.as_deref().is_none_or(|t| !t.contains('\x1b')));
}

#[test]
fn utf8_split_and_invalid() {
    let bytes = "héllo 日本 🙂".as_bytes();
    // Split inside the 3-byte "日".
    let split = bytes.iter().position(|&b| b == 0xe6).unwrap() + 1;
    let (first, second) = bytes.split_at(split);
    let (a, b) = round_trip_chunks(&[first, second, b"\xff\xfe\r\n"], 80, 24);
    assert_eq!(first_difference(&a, &b), None);
    let text: String = a.screen[0].cells.iter().map(|c| c.c).collect();
    assert!(text.starts_with("héllo "), "{text}");
    assert!(text.contains('日'), "{text}");
    assert_eq!(text.matches('\u{fffd}').count(), 2, "{text}");
    let restored: String = b.screen[0].cells.iter().map(|c| c.c).collect();
    assert!(restored.contains('\u{fffd}'));
}

#[test]
fn resize_after_seed() {
    let mut input = numbered(60);
    input.extend_from_slice("w".repeat(150).as_bytes());
    let (mut a, mut b) = round_trip_terminals(&[&input], 80, 24);
    a.resize(60, 24);
    b.resize(60, 24);
    assert_eq!(first_difference(&Snapshot::of(&a), &Snapshot::of(&b)), None);
    a.resize(100, 30);
    b.resize(100, 30);
    assert_eq!(first_difference(&Snapshot::of(&a), &Snapshot::of(&b)), None);
}

#[test]
fn exclusions_are_ignored() {
    // Tab stops, character sets and the saved cursor (DECSC) are not part of the seed,
    // and the snapshot does not compare them, so the round trip still passes.
    // A tab stop at column 5, then a tab from column 0 lands there on A only.
    let (mut ta, mut tb) =
        round_trip_terminals(&[b"\x1b[1;6H\x1bH\x1b[2J\x1b[H\x1b(0\x1b7"], 80, 24);
    assert_eq!(
        first_difference(&Snapshot::of(&ta), &Snapshot::of(&tb)),
        None
    );
    ta.feed(b"\t#");
    tb.feed(b"\t#");
    assert_ne!(
        Snapshot::of(&ta).screen[0].cells.len(),
        Snapshot::of(&tb).screen[0].cells.len(),
        "tab stops are a documented exclusion: A tabs to column 5, B to column 8"
    );
}

#[test]
fn seed_of_a_fresh_terminal_matches() {
    let t = Terminal::new(80, 24, 100);
    let mut b = Terminal::new(80, 24, 100);
    b.feed(&t.seed());
    assert_eq!(first_difference(&Snapshot::of(&t), &Snapshot::of(&b)), None);
}

#[test]
#[ignore = "timing check: cargo test --release -p msd --test seed_roundtrip -- --ignored --nocapture"]
fn large_history_seeds_quickly() {
    let mut t = Terminal::new(200, 50, 10_000);
    let line = format!("\x1b[32m{}\x1b[0m{}\r\n", "a".repeat(100), "b".repeat(98));
    for _ in 0..10_050 {
        t.feed(line.as_bytes());
    }
    let start = std::time::Instant::now();
    let seed = t.seed();
    let took = start.elapsed();
    eprintln!("seed of 10000 x 200: {} bytes in {took:?}", seed.len());
    assert!(took.as_secs_f64() < 1.0);
}

#[test]
fn pseudo_random_streams_round_trip() {
    // A small deterministic generator mixing text, styles, cursor moves, scrolling and modes.
    let pieces: &[&str] = &[
        "abc",
        " ",
        "日本",
        "e\u{301}",
        "\r\n",
        "\n",
        "\r",
        "\t",
        "\x08",
        "\x1b[1m",
        "\x1b[4:3m",
        "\x1b[7m",
        "\x1b[0m",
        "\x1b[22m",
        "\x1b[31m",
        "\x1b[48;5;100m",
        "\x1b[38;2;1;2;3m",
        "\x1b[39m",
        "\x1b[49m",
        "\x1b[58;5;9m",
        "\x1b[59m",
        "\x1b[3;7H",
        "\x1b[2A",
        "\x1b[5C",
        "\x1b[K",
        "\x1b[1K",
        "\x1b[2J",
        "\x1b[3L",
        "\x1b[2M",
        "\x1b[4@",
        "\x1b[2P",
        "\x1b[3X",
        "\x1b[2S",
        "\x1b[T",
        "\x1b[4;12r",
        "\x1b[r",
        "\x1b[?6h",
        "\x1b[?6l",
        "\x1b[?7l",
        "\x1b[?7h",
        "\x1b[?25l",
        "\x1b[?25h",
        "\x1b[?1049h",
        "\x1b[?1049l",
        "\x1b]8;;http://e.x\x07",
        "\x1b]8;;\x07",
        "\x1b[?2004h",
        "\x1b[?1000h",
        "\x1b[6 q",
        "\x1bM",
        "\x1bD",
        "\x1bE",
        "\x1b7",
        "\x1b8",
        "\x1b]2;t\x07",
        "x".repeat(40).leak(),
    ];
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let fails = |parts: &[&str], cols: u16, rows: u16| {
        let input: String = parts.concat();
        round_trip_continued_report(&[input.as_bytes()], cols, rows)
    };
    let cases = std::env::var("SEED_FUZZ_CASES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(300);
    let mut skipped = 0;
    for case in 0..cases {
        let (cols, rows) = (6 + (next() % 30) as u16, 3 + (next() % 10) as u16);
        let mut parts: Vec<&str> = (0..(20 + next() % 200))
            .map(|_| pieces[(next() % pieces.len() as u64) as usize])
            .collect();
        let (difference, was_skipped) = fails(&parts, cols, rows);
        skipped += usize::from(was_skipped);
        if difference.is_some() {
            // Shrink to a small repro before reporting.
            let mut i = 0;
            while i < parts.len() {
                let mut shorter = parts.clone();
                shorter.remove(i);
                if fails(&shorter, cols, rows).0.is_some() {
                    parts = shorter;
                } else {
                    i += 1;
                }
            }
            panic!(
                "case {case} ({cols}x{rows}): {:?}: {:?}",
                parts.concat(),
                fails(&parts, cols, rows).0
            );
        }
    }
    eprintln!("continuations skipped in {skipped} of {cases} cases");
    assert!(
        skipped * 20 <= cases,
        "continuations were skipped in {skipped} of {cases} cases (limit 5%)"
    );
}

#[test]
fn pending_wrap_is_restored() {
    // A full-width line leaves the cursor on the last column owing a wrap.
    let line = "=".repeat(80);
    let (a, _) = assert_same(format!("{line}X{}", "").as_bytes());
    assert!(!a.cursor.pending_wrap);
    let (a, b) = assert_same(line.as_bytes());
    assert!(a.cursor.pending_wrap && b.cursor.pending_wrap);
    assert_same(format!("{line}\x1b[31m").as_bytes());
    // A wide character in the last two columns, and combining marks on the last cell.
    assert_same(format!("{}日", "a".repeat(78)).as_bytes());
    assert_same(format!("{}e\u{301}", "a".repeat(79)).as_bytes());
}

#[test]
fn the_pen_is_restored() {
    // Background set, then erase and scroll rely on it.
    assert_same(b"hi\x1b[41m");
    assert_same(b"hi\x1b[1;4:3;38;5;9;58:2::1:2:3m");
    // An open hyperlink, then more text.
    let (a, b) = assert_same(b"\x1b]8;;u\x1b\\");
    assert!(a.cursor.template.hyperlink.is_some());
    assert_eq!(a.cursor.template, b.cursor.template);
    assert_same(b"\x1b]8;;u\x1b\\link text");
    // Alternate screen with its own pen.
    assert_same(b"main\x1b[?1049h\x1b[42malt");
}

mod property {
    use super::*;
    use proptest::prelude::*;

    /// One piece of terminal output. `cols`/`rows` of the screen are not known when tokens are
    /// drawn, so positions and line lengths are bounded by the smallest screen (20 x 5) or
    /// fractions of it; going past the edge is also legal terminal input and is clamped.
    fn token() -> impl Strategy<Value = String> {
        prop_oneof![
            "[ -~]{1,30}",
            prop::sample::select(vec!["日本語", "한국어", "😀", "🧑‍💻", "é", "e\u{301}", "ｱｲｳ"])
                .prop_map(str::to_owned),
            Just("\r\n".to_owned()),
            prop::collection::vec(
                prop_oneof![
                    (0u8..=9).prop_map(|n| n.to_string()),
                    (30u8..=37).prop_map(|n| n.to_string()),
                    (40u8..=47).prop_map(|n| n.to_string()),
                    (90u8..=97).prop_map(|n| n.to_string()),
                    any::<u8>().prop_map(|n| format!("38;5;{n}")),
                    any::<u8>().prop_map(|n| format!("48;5;{n}")),
                    (any::<u8>(), any::<u8>(), any::<u8>())
                        .prop_map(|(r, g, b)| format!("38;2;{r};{g};{b}")),
                    (any::<u8>(), any::<u8>(), any::<u8>())
                        .prop_map(|(r, g, b)| format!("48;2;{r};{g};{b}")),
                    Just("4:3".to_owned()),
                    Just("39".to_owned()),
                    Just("49".to_owned()),
                ],
                0..4
            )
            .prop_map(|params| format!("\x1b[{}m", params.join(";"))),
            (1u16..=5, 1u16..=20).prop_map(|(r, c)| format!("\x1b[{r};{c}H")),
            (0u8..=2).prop_map(|n| format!("\x1b[{n}K")),
            (0u8..=3).prop_map(|n| format!("\x1b[{n}J")),
            Just("\x1b[?1049h".to_owned()),
            Just("\x1b[?1049l".to_owned()),
            Just("\x1b[?2004h".to_owned()),
            Just("\x1b[?2004l".to_owned()),
            (1u8..=6).prop_map(|n| format!("\x1b[{n}S")),
            (1u8..=6).prop_map(|n| format!("\x1b[{n}T")),
            (1usize..=300).prop_map(|n| "w".repeat(n)),
            prop::sample::select(vec!["http://a.example/", "https://b.example/x?y=1"])
                .prop_map(|url| format!("\x1b]8;;{url}\x1b\\link\x1b]8;;\x1b\\")),
        ]
    }

    /// Cuts `bytes` at the given fractions of its length, in order.
    fn split<'a>(bytes: &'a [u8], cuts: &[usize]) -> Vec<&'a [u8]> {
        let mut points: Vec<usize> = cuts.iter().map(|c| c % (bytes.len() + 1)).collect();
        points.sort_unstable();
        let mut chunks = Vec::new();
        let mut last = 0;
        for p in points {
            chunks.push(&bytes[last..p]);
            last = p;
        }
        chunks.push(&bytes[last..]);
        chunks
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn random_streams_round_trip(
            tokens in prop::collection::vec(token(), 1..=200),
            cols in 20u16..=120,
            rows in 5u16..=50,
            cuts in prop::collection::vec(any::<usize>(), 0..8),
        ) {
            let input = tokens.concat();
            let chunks = split(input.as_bytes(), &cuts);
            let (difference, _skipped) = round_trip_continued_report(&chunks, cols, rows);
            prop_assert_eq!(difference, None);
        }
    }
}

#[test]
fn wrap_owed_on_a_wrapped_row_keeps_the_wrap_flag() {
    // Found by the property test: a long line leaves a wrap owed on its last row, then a reverse
    // scroll pushes the line down under the cursor. The seed owes the wrap and keeps the flag.
    let input = format!("{}\x1b[1T", "w".repeat(242));
    let (a, b) = round_trip(input.as_bytes(), 22, 16);
    assert_eq!(first_difference(&a, &b), None);
    assert_eq!(
        round_trip_continued_report(&[input.as_bytes()], 22, 16),
        (None, false)
    );
}

#[test]
fn wrap_owed_on_a_wrapped_row_in_edge_places_round_trips() {
    let w = "w".repeat(242);
    let inputs = [
        // A wide character leads the row the wrap flows into.
        format!("{w}\x1b[1T\x1b7\x1b[11;1H\u{65e5}\x1b8"),
        // A wrapped row at the bottom of the scrolling region, then origin mode.
        format!("\x1b[3;11r{w}\x1b[1T"),
        format!("\x1b[3;11r\x1b[?6h{w}\x1b[1T"),
        // Styled and linked cells on both sides of the wrap.
        format!("\x1b[1;31m{}\x1b]8;;http://x\x1b\\\x1b[1T", "w".repeat(242)),
    ];
    for input in inputs {
        let mut t = Terminal::new(22, 16, 100);
        t.feed(input.as_bytes());
        // The state under test: the seed saves and restores the cursor to keep the wrap flag.
        assert!(
            String::from_utf8_lossy(&t.seed()).contains("\x1b7"),
            "{input:?}"
        );
        let (a, b) = round_trip(input.as_bytes(), 22, 16);
        assert_eq!(first_difference(&a, &b), None, "{input:?}");
        assert_eq!(
            round_trip_continued(&[input.as_bytes()], 22, 16),
            None,
            "{input:?}"
        );
    }
}

/// A respawn re-sends the seed into terminals that still show the old program's state.
#[test]
fn reseeding_the_same_terminal_restores_the_cursor_and_clears_the_title() {
    let mut old = Terminal::new(80, 24, 100);
    old.feed(b"\x1b]2;Old Program\x07old output\x1b[?25l");
    let mut client = Terminal::new(80, 24, 100);
    client.feed(&old.seed());
    let shown = Snapshot::of(&client);
    assert_eq!(shown.title.as_deref(), Some("Old Program"));
    assert!(!shown.cursor.visible, "the old state must be showing");

    // The session restarted: visible cursor, no title.
    let mut restarted = Terminal::new(80, 24, 100);
    restarted.feed(b"fresh");
    client.feed(&restarted.seed());
    let (a, b) = (Snapshot::of(&restarted), Snapshot::of(&client));
    assert_eq!(first_difference(&a, &b), None);
    assert_eq!(b.title, None);
    assert!(b.cursor.visible);
    // And the other way round: a hidden cursor and a title replace a visible one and none.
    restarted.feed(b"\x1b]2;New\x07\x1b[?25l");
    client.feed(&restarted.seed());
    assert_eq!(
        first_difference(&Snapshot::of(&restarted), &Snapshot::of(&client)),
        None
    );
}
