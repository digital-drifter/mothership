//! Every recorded session in `corpus/` must survive the seed round trip.

use msd::testing::{Row, Snapshot, first_difference, round_trip};
use std::path::Path;

/// The visible screen as plain text, one line per row.
fn screen_text(snapshot: &Snapshot) -> String {
    let text = |row: &Row| row.cells.iter().map(|c| c.c).collect::<String>();
    snapshot
        .screen
        .iter()
        .map(|row| text(row).trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `<name>.<cols>x<rows>.bin` gives the size the session was recorded at.
fn size_of(path: &Path) -> (u16, u16) {
    let name = path.file_name().unwrap().to_string_lossy();
    let size = name
        .strip_suffix(".bin")
        .and_then(|stem| stem.rsplit('.').next())
        .unwrap_or_else(|| panic!("{name}: not <name>.<cols>x<rows>.bin"));
    let (cols, rows) = size
        .split_once('x')
        .unwrap_or_else(|| panic!("{name}: no <cols>x<rows> in the name"));
    (
        cols.parse()
            .unwrap_or_else(|_| panic!("{name}: bad columns")),
        rows.parse().unwrap_or_else(|_| panic!("{name}: bad rows")),
    )
}

#[test]
fn corpus_round_trips() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "bin"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no recordings in {}", dir.display());
    for path in files {
        let (cols, rows) = size_of(&path);
        let bytes = std::fs::read(&path).unwrap();
        let (a, b) = round_trip(&bytes, cols, rows);
        let name = path.file_name().unwrap().to_string_lossy();
        // A recording that parses to a blank screen would pass vacuously.
        assert!(
            !screen_text(&a).trim().is_empty() || a.alt.is_some() || !a.history.is_empty(),
            "{name}: the recording leaves nothing on screen"
        );
        assert_eq!(
            screen_text(&b),
            screen_text(&a),
            "{name}: the restored screen text differs"
        );
        assert_eq!(first_difference(&a, &b), None, "{name}");
    }
}
