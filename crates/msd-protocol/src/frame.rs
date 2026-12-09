//! Length-prefixed framing: `u32 length (big-endian, includes the type byte) | u8 type | payload`.

use std::fmt;

/// Version of the wire protocol spoken by this crate.
pub const PROTOCOL_VERSION: u32 = 1;
/// Largest allowed frame, counted as the length field counts it (type byte plus payload).
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

const TYPE_JSON: u8 = 0;
const TYPE_OUTPUT: u8 = 1;
const TYPE_INPUT: u8 = 2;

/// One frame on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A UTF-8 JSON message.
    Json(Vec<u8>),
    /// Terminal output for a session (daemon to client).
    Output { session: String, data: Vec<u8> },
    /// Terminal input for a session (client to daemon).
    Input { session: String, data: Vec<u8> },
}

/// Why a frame could not be encoded or decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    /// The frame's length (type byte included) exceeds [`MAX_FRAME`].
    TooLarge(usize),
    /// The type byte is not a known frame type.
    UnknownType(u8),
    /// The frame's contents don't match its type.
    Malformed(&'static str),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::TooLarge(n) => {
                write!(f, "frame of {n} bytes exceeds the {MAX_FRAME} byte limit")
            }
            FrameError::UnknownType(t) => write!(f, "unknown frame type {t}"),
            FrameError::Malformed(why) => write!(f, "malformed frame: {why}"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Appends the encoding of `frame` to `out`. On error `out` is left untouched.
pub fn encode(frame: &Frame, out: &mut Vec<u8>) -> Result<(), FrameError> {
    let (ty, session, data): (u8, Option<&str>, &[u8]) = match frame {
        Frame::Json(data) => (TYPE_JSON, None, data),
        Frame::Output { session, data } => (TYPE_OUTPUT, Some(session), data),
        Frame::Input { session, data } => (TYPE_INPUT, Some(session), data),
    };
    let name_len = session.map_or(0, |s| 4 + s.len());
    let len = 1usize
        .checked_add(name_len)
        .and_then(|n| n.checked_add(data.len()))
        .ok_or(FrameError::TooLarge(usize::MAX))?;
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    out.reserve(4 + len);
    out.extend_from_slice(&(len as u32).to_be_bytes());
    out.push(ty);
    if let Some(s) = session {
        out.extend_from_slice(&(s.len() as u32).to_be_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    out.extend_from_slice(data);
    Ok(())
}

/// Incremental decoder: feed it bytes as they arrive, pull complete frames out.
///
/// After an error the stream is out of sync and the connection should be dropped.
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buf: Vec<u8>,
    pos: usize,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds received bytes to the internal buffer.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.pos > 0 && self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        } else if self.pos > 64 * 1024 {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// Returns the next complete frame, or `None` if more bytes are needed.
    ///
    /// A bad length or type is reported as soon as its header is in, without waiting for the payload.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, FrameError> {
        let avail = &self.buf[self.pos..];
        if avail.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_be_bytes([avail[0], avail[1], avail[2], avail[3]]) as usize;
        if len > MAX_FRAME {
            return Err(FrameError::TooLarge(len));
        }
        if len == 0 {
            return Err(FrameError::Malformed("empty frame"));
        }
        if avail.len() < 5 {
            return Ok(None);
        }
        let ty = avail[4];
        if !matches!(ty, TYPE_JSON | TYPE_OUTPUT | TYPE_INPUT) {
            return Err(FrameError::UnknownType(ty));
        }
        if avail.len() < 4 + len {
            return Ok(None);
        }
        let payload = &avail[5..4 + len];
        let frame = match ty {
            TYPE_JSON => Frame::Json(payload.to_vec()),
            _ => {
                if payload.len() < 4 {
                    return Err(FrameError::Malformed("missing session name length"));
                }
                let n =
                    u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
                let rest = &payload[4..];
                if n > rest.len() {
                    return Err(FrameError::Malformed("session name runs past the frame"));
                }
                let session = std::str::from_utf8(&rest[..n])
                    .map_err(|_| FrameError::Malformed("session name is not UTF-8"))?
                    .to_owned();
                let data = rest[n..].to_vec();
                if ty == TYPE_OUTPUT {
                    Frame::Output { session, data }
                } else {
                    Frame::Input { session, data }
                }
            }
        };
        self.pos += 4 + len;
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_frames() -> Vec<Frame> {
        vec![
            Frame::Json(br#"{"id":1,"op":"list"}"#.to_vec()),
            Frame::Output {
                session: "a".into(),
                data: b"hello".to_vec(),
            },
            Frame::Input {
                session: "b-2".into(),
                data: vec![0, 1, 2, 255],
            },
        ]
    }

    #[test]
    fn frame_round_trips_each_type() {
        let mut frames = sample_frames();
        frames.push(Frame::Json(Vec::new()));
        frames.push(Frame::Output {
            session: "e".into(),
            data: Vec::new(),
        });
        frames.push(Frame::Input {
            session: "e".into(),
            data: Vec::new(),
        });
        frames.push(Frame::Output {
            session: "big".into(),
            data: vec![7u8; 1024 * 1024],
        });
        for frame in frames {
            let mut buf = Vec::new();
            encode(&frame, &mut buf).unwrap();
            let mut dec = FrameDecoder::new();
            dec.push(&buf);
            assert_eq!(dec.next_frame().unwrap(), Some(frame));
            assert_eq!(dec.next_frame().unwrap(), None);
        }
    }

    #[test]
    fn decoder_handles_byte_at_a_time() {
        let frames = sample_frames();
        let mut buf = Vec::new();
        for f in &frames {
            encode(f, &mut buf).unwrap();
        }
        let mut dec = FrameDecoder::new();
        let mut got = Vec::new();
        for b in &buf {
            dec.push(std::slice::from_ref(b));
            while let Some(f) = dec.next_frame().unwrap() {
                got.push(f);
            }
        }
        assert_eq!(got, frames);
        assert_eq!(dec.next_frame().unwrap(), None);
    }

    #[test]
    fn decoder_rejects_oversized_length() {
        let mut dec = FrameDecoder::new();
        dec.push(&((MAX_FRAME as u32) + 1).to_be_bytes());
        assert!(matches!(dec.next_frame(), Err(FrameError::TooLarge(_))));
    }

    #[test]
    fn decoder_rejects_unknown_type() {
        let mut dec = FrameDecoder::new();
        dec.push(&[0, 0, 0, 1, 9]);
        assert_eq!(dec.next_frame(), Err(FrameError::UnknownType(9)));
    }

    #[test]
    fn encode_rejects_oversized_frame() {
        let frame = Frame::Json(vec![0u8; MAX_FRAME]);
        let mut out = Vec::new();
        assert!(matches!(
            encode(&frame, &mut out),
            Err(FrameError::TooLarge(_))
        ));
        assert!(out.is_empty());
    }

    #[test]
    fn decoder_rejects_malformed_session_header() {
        let mut dec = FrameDecoder::new();
        // type 1, name length 50 but only 2 bytes follow
        dec.push(&[0, 0, 0, 7, 1, 0, 0, 0, 50, b'a', b'b']);
        assert!(matches!(dec.next_frame(), Err(FrameError::Malformed(_))));
    }
}
