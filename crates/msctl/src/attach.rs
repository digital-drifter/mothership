//! `attach` (an interactive terminal over a session) and `record` (a file of its output).

use crate::client::{Client, ClientError, ConnectOptions, IncomingItem};
use msd_protocol::{DetachReason, Event};
use std::io::{IsTerminal, Read, Write};
use tokio::sync::mpsc;

/// The default detach key, Ctrl-].
pub const DEFAULT_DETACH_KEY: u8 = 0x1d;

/// Reads `ctrl-<letter>` or `ctrl-]` into the byte the terminal sends for it.
pub fn parse_detach_key(spec: &str) -> Result<u8, String> {
    let bad = || format!("bad detach key {spec:?}: use ctrl-<letter> or ctrl-]");
    let lower = spec.to_ascii_lowercase();
    let key = lower.strip_prefix("ctrl-").ok_or_else(bad)?;
    match key.as_bytes() {
        [b @ b'a'..=b'z'] => Ok(b & 0x1f),
        b"]" => Ok(0x1d),
        _ => Err(bad()),
    }
}

/// Splits typed bytes at the detach key: what came before it, and whether it was there.
pub fn split_on_detach(bytes: &[u8], key: u8) -> (&[u8], bool) {
    match bytes.iter().position(|&b| b == key) {
        Some(i) => (&bytes[..i], true),
        None => (bytes, false),
    }
}

/// Puts the terminal in raw mode and puts it back on drop, including during a panic.
struct RawGuard {
    #[cfg(windows)]
    saved: windows_vt::Modes,
}

impl RawGuard {
    fn enter() -> std::io::Result<RawGuard> {
        #[cfg(windows)]
        let saved = windows_vt::save();
        crossterm::terminal::enable_raw_mode()?;
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = crossterm::terminal::disable_raw_mode();
            #[cfg(windows)]
            windows_vt::restore(saved);
            previous(info);
        }));
        #[cfg(windows)]
        windows_vt::enable();
        Ok(RawGuard {
            #[cfg(windows)]
            saved,
        })
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
        // After crossterm, so the exact original modes win (crossterm never clears VT input).
        #[cfg(windows)]
        windows_vt::restore(self.saved);
    }
}

#[cfg(windows)]
mod windows_vt {
    use windows_sys::Win32::System::Console::{
        ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
        GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
    };

    /// The console modes to put back.
    #[derive(Clone, Copy)]
    pub struct Modes {
        input: Option<u32>,
        output: Option<u32>,
    }

    fn mode_of(which: u32) -> Option<u32> {
        // SAFETY: plain console query on a standard handle; failure means "not a console".
        unsafe {
            let mut mode = 0;
            (GetConsoleMode(GetStdHandle(which), &mut mode) != 0).then_some(mode)
        }
    }

    fn set_mode(which: u32, mode: u32) {
        // SAFETY: as in `mode_of`; a failure leaves the mode as it was.
        unsafe {
            SetConsoleMode(GetStdHandle(which), mode);
        }
    }

    /// Reads the console's current input and output modes. Call before raw mode.
    pub fn save() -> Modes {
        Modes {
            input: mode_of(STD_INPUT_HANDLE),
            output: mode_of(STD_OUTPUT_HANDLE),
        }
    }

    /// Turns on VT input (keys arrive as escape sequences) and VT output processing.
    /// Call after raw mode, which would otherwise overwrite the input mode.
    pub fn enable() {
        if let Some(mode) = mode_of(STD_INPUT_HANDLE) {
            set_mode(STD_INPUT_HANDLE, mode | ENABLE_VIRTUAL_TERMINAL_INPUT);
        }
        if let Some(mode) = mode_of(STD_OUTPUT_HANDLE) {
            set_mode(STD_OUTPUT_HANDLE, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
    }

    pub fn restore(saved: Modes) {
        if let Some(mode) = saved.input {
            set_mode(STD_INPUT_HANDLE, mode);
        }
        if let Some(mode) = saved.output {
            set_mode(STD_OUTPUT_HANDLE, mode);
        }
    }

    /// Reads UTF-16 units from the console. Unlike Rust's stdin, a Ctrl-Z arrives as a unit
    /// instead of ending the stream. The reader gives `None` on end of input or failure.
    /// This returns `None` when stdin isn't a console.
    pub fn console_reader() -> Option<impl FnMut(&mut [u16]) -> Option<usize>> {
        use windows_sys::Win32::System::Console::ReadConsoleW;
        mode_of(STD_INPUT_HANDLE)?;
        Some(move |buf: &mut [u16]| {
            let mut read = 0u32;
            // SAFETY: the buffer is valid for `buf.len()` units and `read` outlives the call.
            let ok = unsafe {
                ReadConsoleW(
                    GetStdHandle(STD_INPUT_HANDLE),
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut read,
                    std::ptr::null(),
                )
            };
            (ok != 0 && read > 0).then_some(read as usize)
        })
    }
}

/// Turns UTF-16 units (as the Windows console delivers them) into UTF-8 bytes, keeping a
/// surrogate pair that is split across reads together.
#[derive(Default)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Utf16Decoder {
    high: Option<u16>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Utf16Decoder {
    fn push(&mut self, units: &[u16]) -> Vec<u8> {
        let mut all: Vec<u16> = self
            .high
            .take()
            .into_iter()
            .chain(units.iter().copied())
            .collect();
        if let Some(&last) = all.last()
            && (0xD800..0xDC00).contains(&last)
        {
            self.high = all.pop();
        }
        String::from_utf16_lossy(&all).into_bytes()
    }
}

/// Tells us when the local terminal changes size.
struct ResizeWatcher {
    #[cfg(unix)]
    signal: tokio::signal::unix::Signal,
    #[cfg(windows)]
    ticker: tokio::time::Interval,
    #[cfg(windows)]
    last: (u16, u16),
}

impl ResizeWatcher {
    fn new() -> std::io::Result<ResizeWatcher> {
        Ok(ResizeWatcher {
            #[cfg(unix)]
            signal: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())?,
            #[cfg(windows)]
            ticker: tokio::time::interval(std::time::Duration::from_millis(250)),
            #[cfg(windows)]
            last: crossterm::terminal::size().unwrap_or((80, 24)),
        })
    }

    /// The new size after the terminal changes, or never once the watcher can't work.
    async fn changed(&mut self) -> (u16, u16) {
        #[cfg(unix)]
        loop {
            if self.signal.recv().await.is_none() {
                return std::future::pending().await;
            }
            if let Ok(size) = crossterm::terminal::size() {
                return size;
            }
        }
        // Windows has no SIGWINCH and reading console events would compete with the stdin
        // reader for input records, so poll the size instead.
        #[cfg(windows)]
        loop {
            self.ticker.tick().await;
            if let Ok(size) = crossterm::terminal::size()
                && size != self.last
            {
                self.last = size;
                return size;
            }
        }
    }
}

/// Raw bytes from stdin, read on a thread because the read blocks. The channel closes when
/// stdin ends.
fn spawn_stdin_reader() -> mpsc::UnboundedReceiver<Vec<u8>> {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        #[cfg(windows)]
        if let Some(mut read) = windows_vt::console_reader() {
            let mut decoder = Utf16Decoder::default();
            let mut units = [0u16; 2048];
            while let Some(n) = read(&mut units) {
                let bytes = decoder.push(&units[..n]);
                if !bytes.is_empty() && tx.send(bytes).is_err() {
                    break;
                }
            }
            return;
        }
        let mut stdin = std::io::stdin().lock();
        let mut buf = [0u8; 4096];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    rx
}

fn write_stdout(data: &[u8]) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(data);
    let _ = out.flush();
}

fn describe(reason: DetachReason) -> &'static str {
    match reason {
        DetachReason::Slow => "too slow to keep up with the output",
        DetachReason::Killed => "the session was killed",
        DetachReason::Requested => "detached",
        DetachReason::Unknown => "detached by the daemon",
    }
}

/// Attaches the local terminal to a session. Returns the process exit code.
pub async fn attach(instance: &str, name: &str, detach_key: u8) -> Result<i32, ClientError> {
    let interactive = std::io::stdin().is_terminal();
    let (cols, rows) = match crossterm::terminal::size() {
        Ok(size) => size,
        // Input from a pipe or file: no terminal to measure or to put in raw mode.
        Err(_) if !interactive => (80, 24),
        Err(e) => {
            return Err(ClientError::Io(std::io::Error::new(
                e.kind(),
                format!("attach needs a terminal: {e}"),
            )));
        }
    };
    let (client, mut incoming) = Client::connect(
        instance,
        ConnectOptions {
            spawn_if_missing: true,
            ..Default::default()
        },
    )
    .await?;
    client.attach(name, Some((cols, rows))).await?;
    let mut resizes = ResizeWatcher::new()?;
    let guard = if interactive {
        Some(RawGuard::enter()?)
    } else {
        None
    };
    let mut stdin = spawn_stdin_reader();
    let (code, farewell) = loop {
        tokio::select! {
            incoming = incoming.next() => match incoming {
                Some(IncomingItem::Output { session, data }) if session == name => write_stdout(&data),
                Some(IncomingItem::Event(Event::Exited { name: n, code })) if n == name => {
                    let shown = code.map_or_else(|| "?".to_owned(), |c| c.to_string());
                    break (0, format!("\r\n[exited {shown}]\r\n"));
                }
                Some(IncomingItem::Event(Event::Detached { name: n, reason })) if n == name => {
                    break (0, format!("\r\n[{}]\r\n", describe(reason)));
                }
                Some(_) => {}
                None => break (1, "\r\n[the connection to the daemon closed]\r\n".to_owned()),
            },
            bytes = stdin.recv() => match bytes {
                Some(bytes) => {
                    let (typed, detach) = split_on_detach(&bytes, detach_key);
                    if !typed.is_empty() {
                        let _ = client.input(name, typed);
                    }
                    if detach {
                        let _ = client.detach(name).await;
                        break (0, "\r\n[detached]\r\n".to_owned());
                    }
                }
                None => {
                    // Nothing more can be typed, so leave the session running and go.
                    let _ = client.detach(name).await;
                    break (0, "\r\n[detached: input ended]\r\n".to_owned());
                }
            },
            (cols, rows) = resizes.changed() => {
                let _ = client.resize(name, cols, rows).await;
            }
        }
    };
    drop(guard);
    write_stdout(farewell.as_bytes());
    Ok(code)
}

/// Writes everything the session sends (seed first) to `path` until Ctrl-C or the session ends.
pub async fn record(
    instance: &str,
    name: &str,
    path: &std::path::Path,
) -> Result<i32, ClientError> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    // A recording can hold secrets typed or printed in the session: keep it private.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    let (client, mut incoming) = Client::connect(
        instance,
        ConnectOptions {
            spawn_if_missing: true,
            ..Default::default()
        },
    )
    .await?;
    client.attach(name, None).await?;
    loop {
        tokio::select! {
            incoming = incoming.next() => match incoming {
                Some(IncomingItem::Output { session, data }) if session == name => {
                    // Unbuffered, so a killed recorder loses nothing.
                    file.write_all(&data)?;
                }
                Some(IncomingItem::Event(Event::Exited { name: n, .. })) if n == name => return Ok(0),
                Some(IncomingItem::Event(Event::Detached { name: n, .. })) if n == name => return Ok(0),
                Some(_) => {}
                None => return Ok(1),
            },
            _ = tokio::signal::ctrl_c() => return Ok(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detach_key_names() {
        assert_eq!(parse_detach_key("ctrl-]"), Ok(0x1d));
        assert_eq!(parse_detach_key("ctrl-a"), Ok(0x01));
        assert_eq!(parse_detach_key("Ctrl-Z"), Ok(0x1a));
        assert!(parse_detach_key("x").is_err());
        assert!(parse_detach_key("ctrl-").is_err());
        assert!(parse_detach_key("ctrl-ab").is_err());
        assert!(parse_detach_key("ctrl-1").is_err());
    }

    #[test]
    fn utf16_decoding_keeps_ctrl_z_and_split_pairs() {
        let mut d = Utf16Decoder::default();
        assert_eq!(d.push(&[0x1a]), vec![0x1a]);
        assert_eq!(d.push(&[0x61, 0xe9]), "a\u{e9}".as_bytes());
        // U+1F600 is the pair D83D DE00, split across two reads.
        assert_eq!(d.push(&[0x62, 0xD83D]), b"b".to_vec());
        assert_eq!(d.push(&[0xDE00, 0x63]), "\u{1F600}c".as_bytes());
        // A lone high surrogate followed by an ordinary unit is replaced, not lost silently.
        assert_eq!(d.push(&[0xD83D]), Vec::<u8>::new());
        assert_eq!(d.push(&[0x64]), "\u{FFFD}d".as_bytes());
    }

    #[test]
    fn splitting_on_the_detach_key() {
        assert_eq!(split_on_detach(b"ab\x1dcd", 0x1d), (&b"ab"[..], true));
        assert_eq!(split_on_detach(b"abcd", 0x1d), (&b"abcd"[..], false));
        assert_eq!(split_on_detach(b"\x1d", 0x1d), (&b""[..], true));
    }
}
