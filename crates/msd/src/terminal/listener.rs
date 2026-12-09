//! Event listener that collects the emulator's replies and title changes.

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::vte::ansi::Rgb;
use std::sync::{Arc, Mutex, MutexGuard};

/// Pixel size of one cell reported to `CSI 14t` / `CSI 16t` queries.
const CELL_WIDTH: u16 = 8;
const CELL_HEIGHT: u16 = 16;

const FOREGROUND: Rgb = Rgb {
    r: 0xd4,
    g: 0xd4,
    b: 0xd4,
};
const BACKGROUND: Rgb = Rgb {
    r: 0x1e,
    g: 0x1e,
    b: 0x1e,
};
const CURSOR: Rgb = Rgb {
    r: 0xd4,
    g: 0xd4,
    b: 0xd4,
};

#[derive(Default)]
pub(crate) struct Shared {
    /// Bytes to write back to the PTY.
    pub replies: Vec<u8>,
    /// A title change not yet applied: `Some(None)` means reset.
    pub title: Option<Option<String>>,
    pub cols: u16,
    pub rows: u16,
}

/// Hands emulator events to the owning `Terminal` through shared state.
#[derive(Clone, Default)]
pub struct Listener(Arc<Mutex<Shared>>);

impl Listener {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self(Arc::new(Mutex::new(Shared {
            cols,
            rows,
            ..Shared::default()
        })))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let mut shared = self.lock();
        match event {
            Event::PtyWrite(s) => shared.replies.extend_from_slice(s.as_bytes()),
            Event::ColorRequest(index, format) => {
                let reply = format(palette(index));
                shared.replies.extend_from_slice(reply.as_bytes());
            }
            Event::TextAreaSizeRequest(format) => {
                let reply = format(WindowSize {
                    num_lines: shared.rows,
                    num_cols: shared.cols,
                    cell_width: CELL_WIDTH,
                    cell_height: CELL_HEIGHT,
                });
                shared.replies.extend_from_slice(reply.as_bytes());
            }
            Event::Title(t) => shared.title = Some(Some(t)),
            Event::ResetTitle => shared.title = Some(None),
            _ => {}
        }
    }
}

const ANSI: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (205, 0, 0),
    (0, 205, 0),
    (205, 205, 0),
    (0, 0, 238),
    (205, 0, 205),
    (0, 205, 205),
    (229, 229, 229),
    (127, 127, 127),
    (255, 0, 0),
    (0, 255, 0),
    (255, 255, 0),
    (92, 92, 255),
    (255, 0, 255),
    (0, 255, 255),
    (255, 255, 255),
];

/// The fixed colour-query palette: xterm's defaults for 0-255, then the
/// foreground (256), background (257) and cursor (258).
pub(crate) fn palette(index: usize) -> Rgb {
    match index {
        0..=15 => {
            let (r, g, b) = ANSI[index];
            Rgb { r, g, b }
        }
        16..=231 => {
            const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let i = index - 16;
            Rgb {
                r: LEVELS[i / 36],
                g: LEVELS[(i / 6) % 6],
                b: LEVELS[i % 6],
            }
        }
        232..=255 => {
            let v = 8 + 10 * (index - 232) as u8;
            Rgb { r: v, g: v, b: v }
        }
        257 => BACKGROUND,
        258 => CURSOR,
        _ => FOREGROUND,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_matches_xterm_defaults() {
        assert_eq!(palette(1), Rgb { r: 205, g: 0, b: 0 });
        assert_eq!(palette(21), Rgb { r: 0, g: 0, b: 255 });
        assert_eq!(
            palette(231),
            Rgb {
                r: 255,
                g: 255,
                b: 255
            }
        );
        assert_eq!(palette(232), Rgb { r: 8, g: 8, b: 8 });
        assert_eq!(
            palette(255),
            Rgb {
                r: 238,
                g: 238,
                b: 238
            }
        );
        assert_eq!(palette(256), FOREGROUND);
        assert_eq!(palette(257), BACKGROUND);
    }
}
