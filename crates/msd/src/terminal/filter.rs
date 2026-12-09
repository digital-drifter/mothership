//! Strips terminal queries from the stream forwarded to clients.
//!
//! The emulator answers queries itself, so a client's terminal must not see them
//! as well, or two answers would reach the program. This is a byte state machine
//! rather than a `vte` parser because it has to pass everything else through
//! byte for byte, and `vte`'s callbacks don't hand back the original bytes.

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
/// Longest prefix held back while deciding whether a sequence is a query.
const MAX_BUFFERED: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Osc,
    Dcs,
}

#[derive(Clone, Copy)]
enum State {
    /// Plain bytes; copy through.
    Ground,
    /// Just saw ESC (held in `buf`).
    Esc,
    /// Inside `ESC [`, still possibly a query (held in `buf`).
    Csi,
    /// Inside an OSC or DCS string, still possibly a query (held in `buf`).
    /// `esc` means an ESC was seen and is waiting for a possible `\`.
    Str { kind: Kind, esc: bool },
    /// A CSI that is not a query: copy through up to its final byte.
    PassCsi,
    /// A string that is not a query: copy through up to its terminator.
    PassStr { kind: Kind, esc: bool },
}

/// Dropped queries that the emulator does not answer, so the daemon must.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryKind {
    /// `CSI > q` / `CSI > 0 q` (XTVERSION).
    Xtversion,
    /// `CSI ? 6 n` (DECXCPR).
    PrivateCursorPosition,
    /// `CSI 16 t` (cell size in pixels).
    CellSizePixels,
    /// `CSI = c` (tertiary device attributes).
    UnitId,
    /// `DCS $ q ... ST` (DECRQSS).
    Decrqss,
}

/// Removes query sequences from a byte stream, keeping state across `push` calls.
pub struct QueryFilter {
    state: State,
    buf: Vec<u8>,
    /// Offset just past the byte being processed, within the current push.
    at: usize,
    found: Vec<(usize, QueryKind)>,
}

impl QueryFilter {
    pub fn new() -> Self {
        Self {
            state: State::Ground,
            buf: Vec::new(),
            at: 0,
            found: Vec::new(),
        }
    }

    /// Filters `bytes`, returning what should be forwarded. Bytes that might
    /// still turn out to be a query are held until the next call.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.push_queries(bytes, &mut Vec::new())
    }

    /// Like [`push`](Self::push), and also reports each dropped query the
    /// emulator won't answer, with the offset in `bytes` just past its end.
    pub fn push_queries(&mut self, bytes: &[u8], queries: &mut Vec<(usize, QueryKind)>) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        for (i, &b) in bytes.iter().enumerate() {
            self.at = i + 1;
            self.byte(b, &mut out);
        }
        queries.append(&mut self.found);
        out
    }

    fn flush(&mut self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.buf);
        self.buf.clear();
    }

    fn byte(&mut self, b: u8, out: &mut Vec<u8>) {
        match self.state {
            State::Ground => {
                if b == ESC {
                    self.buf.push(b);
                    self.state = State::Esc;
                } else {
                    out.push(b);
                }
            }
            State::Esc => match b {
                b'[' => {
                    self.buf.push(b);
                    self.state = State::Csi;
                }
                b']' | b'P' => {
                    self.buf.push(b);
                    let kind = if b == b']' { Kind::Osc } else { Kind::Dcs };
                    self.state = State::Str { kind, esc: false };
                }
                ESC => {
                    // The first ESC was a lone one; this one starts afresh.
                    self.flush(out);
                    self.buf.push(b);
                }
                _ => {
                    self.buf.push(b);
                    self.flush(out);
                    self.state = State::Ground;
                }
            },
            State::Csi => self.csi_byte(b, out),
            State::Str { kind, esc } => self.str_byte(kind, esc, b, out),
            State::PassCsi => match b {
                ESC => self.restart_escape(out),
                0x40..=0x7e => {
                    out.push(b);
                    self.state = State::Ground;
                }
                _ => out.push(b),
            },
            State::PassStr { kind, esc } => {
                if esc {
                    if b == b'\\' {
                        out.extend_from_slice(&[ESC, b]);
                        self.state = State::Ground;
                    } else {
                        // ESC aborts the string and starts a new sequence.
                        self.state = State::Ground;
                        self.byte(ESC, out);
                        self.byte(b, out);
                    }
                } else if b == ESC {
                    self.state = State::PassStr { kind, esc: true };
                } else if b == BEL && kind == Kind::Osc {
                    out.push(b);
                    self.state = State::Ground;
                } else {
                    out.push(b);
                }
            }
        }
    }

    /// An ESC arrived while passing a sequence through: start a new one.
    fn restart_escape(&mut self, out: &mut Vec<u8>) {
        self.state = State::Ground;
        self.byte(ESC, out);
    }

    fn csi_byte(&mut self, b: u8, out: &mut Vec<u8>) {
        match b {
            ESC => {
                self.flush(out);
                self.restart_escape(out);
            }
            0x20..=0x3f => {
                self.buf.push(b);
                if !csi_could_become_query(&self.buf[2..]) || self.buf.len() >= MAX_BUFFERED {
                    self.flush(out);
                    self.state = State::PassCsi;
                }
            }
            0x40..=0x7e => {
                let dropped = is_csi_query(&self.buf[2..], b);
                if dropped {
                    if let Some(kind) = csi_kind(&self.buf[2..], b) {
                        self.found.push((self.at, kind));
                    }
                    self.buf.clear();
                } else {
                    self.buf.push(b);
                    self.flush(out);
                }
                self.state = State::Ground;
            }
            _ => {
                // A control byte or non-ASCII: not something we recognise.
                self.buf.push(b);
                self.flush(out);
                self.state = State::Ground;
            }
        }
    }

    fn str_byte(&mut self, kind: Kind, esc: bool, b: u8, out: &mut Vec<u8>) {
        if esc {
            if b == b'\\' {
                self.finish_str(kind, &[ESC, b], out);
            } else {
                // ESC aborted the string; what we held is not a query.
                self.flush(out);
                self.state = State::Ground;
                self.byte(ESC, out);
                self.byte(b, out);
            }
            return;
        }
        match b {
            ESC => self.state = State::Str { kind, esc: true },
            BEL if kind == Kind::Osc => self.finish_str(kind, &[BEL], out),
            _ => {
                self.buf.push(b);
                let could = match kind {
                    Kind::Osc => osc_could_become_query(&self.buf[2..]),
                    Kind::Dcs => dcs_could_become_query(&self.buf[2..]),
                };
                if !could || self.buf.len() >= MAX_BUFFERED {
                    self.flush(out);
                    self.state = State::PassStr { kind, esc: false };
                }
            }
        }
    }

    fn finish_str(&mut self, kind: Kind, terminator: &[u8], out: &mut Vec<u8>) {
        let body = &self.buf[2..];
        let dropped = match kind {
            Kind::Osc => is_osc_query(body),
            Kind::Dcs => body.starts_with(b"$q"),
        };
        if dropped {
            if kind == Kind::Dcs {
                self.found.push((self.at, QueryKind::Decrqss));
            }
            self.buf.clear();
        } else {
            self.flush(out);
            out.extend_from_slice(terminator);
        }
        self.state = State::Ground;
    }
}

impl Default for QueryFilter {
    fn default() -> Self {
        Self::new()
    }
}

fn all_digits(b: &[u8]) -> bool {
    b.iter().all(u8::is_ascii_digit)
}

/// `body` is everything between `ESC [` and the final byte.
fn is_csi_query(body: &[u8], fin: u8) -> bool {
    match (body, fin) {
        (b"5" | b"6" | b"?6", b'n') => true,
        (b"" | b"0" | b">" | b">0" | b"=", b'c') => true,
        (b">" | b">0", b'q') => true,
        (b"?", b'u') => true,
        (b"14" | b"16" | b"18", b't') => true,
        (b, b'p') => {
            // DECRQM: `CSI ? Ps $ p` or `CSI Ps $ p`.
            let Some(ps) = b.strip_suffix(b"$") else {
                return false;
            };
            let ps = ps.strip_prefix(b"?").unwrap_or(ps);
            !ps.is_empty() && all_digits(ps)
        }
        _ => false,
    }
}

/// The kind of a dropped CSI query, if the emulator doesn't answer it itself.
fn csi_kind(body: &[u8], fin: u8) -> Option<QueryKind> {
    match (body, fin) {
        (b">" | b">0", b'q') => Some(QueryKind::Xtversion),
        (b"?6", b'n') => Some(QueryKind::PrivateCursorPosition),
        (b"16", b't') => Some(QueryKind::CellSizePixels),
        (b"=", b'c') => Some(QueryKind::UnitId),
        _ => None,
    }
}

/// Whether more bytes could still make `body` into a query.
fn csi_could_become_query(body: &[u8]) -> bool {
    match body.first() {
        None => true,
        Some(b'>') => b">0".starts_with(body),
        Some(b'=') => body == b"=",
        Some(b'?') => {
            let rest = &body[1..];
            let digits = rest.strip_suffix(b"$").unwrap_or(rest);
            all_digits(digits)
        }
        Some(_) => {
            let digits = body.strip_suffix(b"$").unwrap_or(body);
            all_digits(digits)
        }
    }
}

/// `body` is everything between `ESC ]` and the terminator.
fn is_osc_query(body: &[u8]) -> bool {
    if matches!(body, b"10;?" | b"11;?" | b"12;?") {
        return true;
    }
    let Some(rest) = body.strip_prefix(b"4;") else {
        return false;
    };
    let Some(n) = rest.strip_suffix(b";?") else {
        return false;
    };
    !n.is_empty() && all_digits(n)
}

fn osc_could_become_query(body: &[u8]) -> bool {
    if b"10;?".starts_with(body) || b"11;?".starts_with(body) || b"12;?".starts_with(body) {
        return true;
    }
    if b"4;".starts_with(body) {
        return true;
    }
    let Some(rest) = body.strip_prefix(b"4;") else {
        return false;
    };
    let rest = rest.strip_suffix(b"?").unwrap_or(rest);
    let rest = rest.strip_suffix(b";").unwrap_or(rest);
    all_digits(rest)
}

fn dcs_could_become_query(body: &[u8]) -> bool {
    b"$q".starts_with(body) || body.starts_with(b"$q")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chunks: &[&[u8]]) -> Vec<u8> {
        let mut f = QueryFilter::new();
        let mut out = Vec::new();
        for c in chunks {
            out.extend(f.push(c));
        }
        out
    }

    #[test]
    fn passes_plain_text_and_sgr() {
        let input = b"hi \x1b[31mred\x1b[0m";
        assert_eq!(run(&[input]), input);
    }

    #[test]
    fn drops_cursor_position_query() {
        assert_eq!(run(&[b"a\x1b[6nb"]), b"ab");
    }

    #[test]
    fn drops_queries_split_across_pushes() {
        assert_eq!(run(&[b"a\x1b[", b"6", b"nb"]), b"ab");
    }

    #[test]
    fn drops_each_listed_query() {
        let queries: &[&[u8]] = &[
            b"\x1b[5n",
            b"\x1b[6n",
            b"\x1b[?6n",
            b"\x1b[c",
            b"\x1b[0c",
            b"\x1b[>c",
            b"\x1b[>0c",
            b"\x1b[=c",
            b"\x1b[?2004$p",
            b"\x1b[4$p",
            b"\x1b[>q",
            b"\x1b[>0q",
            b"\x1b[?u",
            b"\x1b[14t",
            b"\x1b[16t",
            b"\x1b[18t",
            b"\x1b]4;1;?\x07",
            b"\x1b]4;255;?\x1b\\",
            b"\x1b]10;?\x07",
            b"\x1b]10;?\x1b\\",
            b"\x1b]11;?\x07",
            b"\x1b]12;?\x1b\\",
            b"\x1bP$qm\x1b\\",
            b"\x1bP$q\"p\x1b\\",
        ];
        for q in queries {
            let mut input = b"x".to_vec();
            input.extend_from_slice(q);
            input.push(b'y');
            assert_eq!(run(&[&input]), b"xy", "whole: {q:?}");
            // And one byte at a time.
            let singles: Vec<&[u8]> = input.chunks(1).collect();
            assert_eq!(run(&singles), b"xy", "split: {q:?}");
        }
    }

    #[test]
    fn keeps_similar_non_queries() {
        let keep: &[&[u8]] = &[
            b"\x1b[6;1H",
            b"\x1b[?1049h",
            b"\x1b[?2004h",
            b"\x1b]0;title\x07",
            b"\x1b]52;c;aGk=\x07",
            b"\x1b]4;1;rgb:00/00/00\x07",
            b"\x1b]11;rgb:00/00/00\x1b\\",
            b"\x1bP1$r0m\x1b\\",
            b"\x1b[?25l",
            b"\x1b(B",
            b"\x1b[15t",
        ];
        for k in keep {
            let mut input = b"x".to_vec();
            input.extend_from_slice(k);
            input.push(b'y');
            assert_eq!(run(&[&input]), input, "whole: {k:?}");
            let singles: Vec<&[u8]> = input.chunks(1).collect();
            assert_eq!(run(&singles), input, "split: {k:?}");
        }
    }

    #[test]
    fn long_osc_passes_through() {
        let mut input = b"\x1b]52;c;".to_vec();
        input.extend(std::iter::repeat_n(b'A', 10 * 1024));
        input.push(0x07);
        assert_eq!(run(&[&input]), input);
        let mut f = QueryFilter::new();
        // Unbuffered: all but the final terminator is emitted without waiting.
        let out = f.push(&input[..input.len() - 1]);
        assert_eq!(out.len(), input.len() - 1);
    }

    #[test]
    fn escape_inside_a_string_starts_a_new_sequence() {
        // ESC aborts an OSC, so the emulator sees (and answers) the query.
        let input = b"\x1b]0;a\x1b[6nb\x07";
        assert_eq!(run(&[input]), b"\x1b]0;ab\x07");
        // But ESC \ is the string terminator and is kept.
        let input = b"\x1b]0;a\x1b\\\x1b[6n";
        assert_eq!(run(&[input]), b"\x1b]0;a\x1b\\");
    }

    #[test]
    fn aborted_sequences_are_flushed() {
        assert_eq!(run(&[b"\x1b[\x1b[6nz"]), b"\x1b[z");
        assert_eq!(run(&[b"\x1b\x1b[6nz"]), b"\x1bz");
    }

    #[test]
    fn reports_unanswered_queries_with_offsets() {
        let mut f = QueryFilter::new();
        let mut q = Vec::new();
        let out = f.push_queries(
            b"a\x1b[>qb\x1b[6n\x1b[?6nc\x1b[16t\x1b[=c\x1bP$qm\x1b\\",
            &mut q,
        );
        assert_eq!(out, b"abc");
        assert_eq!(
            q,
            vec![
                (5, QueryKind::Xtversion),
                (15, QueryKind::PrivateCursorPosition),
                (21, QueryKind::CellSizePixels),
                (25, QueryKind::UnitId),
                (32, QueryKind::Decrqss),
            ]
        );
        // A query split over pushes is reported on the push that completes it.
        let mut q = Vec::new();
        assert!(f.push_queries(b"x\x1b[>", &mut q).len() == 1 && q.is_empty());
        assert!(f.push_queries(b"0q", &mut q).is_empty());
        assert_eq!(q, vec![(2, QueryKind::Xtversion)]);
    }
}
