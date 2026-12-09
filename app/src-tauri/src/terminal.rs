//! The bridge between daemon output and the terminal view: one attachment at a time, whose
//! frames go to the UI over a binary channel. Frame byte 0 is the kind: 0x00 output (the rest
//! is the raw bytes), 0x01 reset, 0x02 exited (UTF-8 JSON `{"code": n | null}`), 0x03 disconnected.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::ipc::{Channel, InvokeResponseBody};

use crate::state::lock;

const FIRST_REATTACH_GAP: Duration = Duration::from_secs(1);
const MAX_REATTACH_GAP: Duration = Duration::from_secs(30);
/// Without a slow detach for this long, the backoff starts over.
const BACKOFF_RESET: Duration = Duration::from_secs(30);

pub fn encode_output(data: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(data.len() + 1);
    frame.push(0x00);
    frame.extend_from_slice(data);
    frame
}

pub fn encode_reset() -> Vec<u8> {
    vec![0x01]
}

pub fn encode_exited(code: Option<i32>) -> Vec<u8> {
    let mut frame = vec![0x02];
    frame.extend_from_slice(serde_json::json!({ "code": code }).to_string().as_bytes());
    frame
}

pub fn encode_disconnected() -> Vec<u8> {
    vec![0x03]
}

/// Decodes `%XX` escapes: the UI percent-encodes the session name it puts in a header.
pub fn decode_header(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where frames go. The real one is a Tauri channel; tests use a fake.
pub trait FrameSink: Send + Sync {
    fn send(&self, frame: Vec<u8>);
}

impl FrameSink for Channel<InvokeResponseBody> {
    fn send(&self, frame: Vec<u8>) {
        if let Err(e) = Channel::send(self, InvokeResponseBody::Raw(frame)) {
            tracing::debug!("terminal channel send failed: {e}");
        }
    }
}

struct Attachment {
    session: String,
    sink: Arc<dyn FrameSink>,
    size: (u16, u16),
    generation: u64,
}

/// A planned reattach after a slow detach.
#[derive(Debug, Clone, PartialEq)]
pub struct Reattach {
    pub session: String,
    pub delay: Duration,
    generation: u64,
}

#[derive(Default)]
struct Inner {
    attachment: Option<Attachment>,
    next_generation: u64,
    last_reattach: Option<Instant>,
    last_slow: Option<Instant>,
    gap: Duration,
}

/// Receives what the pump reads from the daemon that concerns an attached terminal.
#[derive(Default)]
pub struct TerminalBridge {
    inner: Mutex<Inner>,
}

impl TerminalBridge {
    /// Makes `session` the attached one and sends the reset frame. Returns the session that
    /// was attached before, for the caller to detach.
    pub fn set_attachment(
        &self,
        session: &str,
        sink: Arc<dyn FrameSink>,
        size: (u16, u16),
    ) -> Option<String> {
        let mut inner = lock(&self.inner);
        inner.next_generation += 1;
        let generation = inner.next_generation;
        sink.send(encode_reset());
        inner
            .attachment
            .replace(Attachment {
                session: session.to_owned(),
                sink,
                size,
                generation,
            })
            .map(|old| old.session)
    }

    pub fn current_session(&self) -> Option<String> {
        lock(&self.inner)
            .attachment
            .as_ref()
            .map(|a| a.session.clone())
    }

    #[cfg(test)]
    pub fn size(&self) -> Option<(u16, u16)> {
        lock(&self.inner).attachment.as_ref().map(|a| a.size)
    }

    pub fn set_size(&self, session: &str, size: (u16, u16)) {
        if let Some(a) = lock(&self.inner).attachment.as_mut()
            && a.session == session
        {
            a.size = size;
        }
    }

    /// Forgets the attachment; returns its session.
    pub fn clear(&self) -> Option<String> {
        lock(&self.inner).attachment.take().map(|a| a.session)
    }

    fn send_to(&self, session: &str, frame: impl FnOnce() -> Vec<u8>) {
        let sink = {
            let inner = lock(&self.inner);
            match inner.attachment.as_ref() {
                Some(a) if a.session == session => a.sink.clone(),
                _ => return,
            }
        };
        sink.send(frame());
    }

    /// Output bytes of `session`.
    pub fn on_output(&self, session: &str, data: Vec<u8>) {
        self.send_to(session, || encode_output(&data));
    }

    /// The process of session `name` exited.
    pub fn on_exited(&self, name: &str, code: Option<i32>) {
        self.send_to(name, || encode_exited(code));
    }

    /// The daemon (or the client library) detached `name` because the app fell behind.
    /// For the attached session, plans a reattach with a backoff of 1 s, 2 s, 4 s ... up to 30 s,
    /// starting over after 30 s without a slow detach.
    pub fn on_detached_slow(&self, name: &str) -> Option<Reattach> {
        let mut inner = lock(&self.inner);
        let attachment = inner.attachment.as_ref().filter(|a| a.session == name)?;
        let generation = attachment.generation;
        let now = Instant::now();
        if inner
            .last_slow
            .is_none_or(|last| now.duration_since(last) >= BACKOFF_RESET)
        {
            inner.gap = FIRST_REATTACH_GAP;
        }
        inner.last_slow = Some(now);
        let gap = inner.gap;
        let at = match inner.last_reattach {
            Some(last) if last + gap > now => last + gap,
            _ => now,
        };
        inner.last_reattach = Some(at);
        inner.gap = (gap * 2).min(MAX_REATTACH_GAP);
        Some(Reattach {
            session: name.to_owned(),
            delay: at.saturating_duration_since(now),
            generation,
        })
    }

    /// Sends the reset frame for a planned reattach that is still current, returning the size
    /// to attach at.
    pub fn begin_reattach(&self, plan: &Reattach) -> Option<(u16, u16)> {
        let (sink, size) = {
            let inner = lock(&self.inner);
            let a = inner.attachment.as_ref()?;
            if a.generation != plan.generation || a.session != plan.session {
                return None;
            }
            (a.sink.clone(), a.size)
        };
        sink.send(encode_reset());
        Some(size)
    }

    /// The connection to the daemon closed.
    pub fn on_disconnected(&self) {
        let sink = lock(&self.inner)
            .attachment
            .as_ref()
            .map(|a| a.sink.clone());
        if let Some(sink) = sink {
            sink.send(encode_disconnected());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Fake(Mutex<Vec<Vec<u8>>>);

    impl FrameSink for Fake {
        fn send(&self, frame: Vec<u8>) {
            self.0.lock().unwrap().push(frame);
        }
    }

    fn attached(session: &str) -> (TerminalBridge, Arc<Fake>) {
        let bridge = TerminalBridge::default();
        let fake = Arc::new(Fake::default());
        bridge.set_attachment(session, fake.clone(), (80, 24));
        (bridge, fake)
    }

    #[test]
    fn frame_encoding() {
        assert_eq!(encode_output(b"hi\x80"), vec![0x00, b'h', b'i', 0x80]);
        assert_eq!(encode_reset(), vec![0x01]);
        let mut exited = vec![0x02];
        exited.extend_from_slice(br#"{"code":2}"#);
        assert_eq!(encode_exited(Some(2)), exited);
        let mut none = vec![0x02];
        none.extend_from_slice(br#"{"code":null}"#);
        assert_eq!(encode_exited(None), none);
        assert_eq!(encode_disconnected(), vec![0x03]);
    }

    #[test]
    fn output_of_other_sessions_is_ignored() {
        let (bridge, fake) = attached("a");
        bridge.on_output("b", b"nope".to_vec());
        bridge.on_output("a", b"yes".to_vec());
        assert_eq!(
            *fake.0.lock().unwrap(),
            vec![encode_reset(), encode_output(b"yes")]
        );
    }

    #[test]
    fn exit_and_disconnect_are_forwarded_for_the_attached_session() {
        let (bridge, fake) = attached("a");
        bridge.on_exited("b", Some(1));
        bridge.on_exited("a", Some(3));
        bridge.on_disconnected();
        assert_eq!(
            *fake.0.lock().unwrap(),
            vec![
                encode_reset(),
                encode_exited(Some(3)),
                encode_disconnected()
            ]
        );
    }

    #[test]
    fn setting_an_attachment_returns_the_previous_session() {
        let (bridge, _fake) = attached("a");
        assert_eq!(bridge.current_session().as_deref(), Some("a"));
        let previous = bridge.set_attachment("b", Arc::new(Fake::default()), (100, 30));
        assert_eq!(previous.as_deref(), Some("a"));
        assert_eq!(bridge.size(), Some((100, 30)));
    }

    #[test]
    fn slow_detach_reattaches_with_a_reset_at_most_once_a_second() {
        let (bridge, fake) = attached("a");
        assert!(bridge.on_detached_slow("b").is_none());
        let first = bridge.on_detached_slow("a").unwrap();
        assert!(first.delay.is_zero());
        let second = bridge.on_detached_slow("a").unwrap();
        assert!(second.delay > Duration::from_millis(500));
        assert_eq!(bridge.begin_reattach(&first), Some((80, 24)));
        assert_eq!(
            *fake.0.lock().unwrap(),
            vec![encode_reset(), encode_reset()]
        );
        // A newer attachment makes the plan stale.
        bridge.set_attachment("a", Arc::new(Fake::default()), (80, 24));
        assert_eq!(bridge.begin_reattach(&second), None);
    }

    #[test]
    fn slow_detach_backs_off_and_is_capped() {
        let (bridge, _fake) = attached("a");
        let first = bridge.on_detached_slow("a").unwrap();
        let second = bridge.on_detached_slow("a").unwrap();
        let third = bridge.on_detached_slow("a").unwrap();
        assert!(first.delay.is_zero());
        assert!(
            second.delay > Duration::from_millis(1500) && second.delay <= Duration::from_secs(2)
        );
        assert!(third.delay > Duration::from_secs(5) && third.delay <= Duration::from_secs(6));
        let mut last = third;
        for _ in 0..10 {
            last = bridge.on_detached_slow("a").unwrap();
        }
        // Delays are measured from now, so they keep growing; the gap itself stops at 30 s.
        assert_eq!(lock(&bridge.inner).gap, MAX_REATTACH_GAP);
        assert!(last.delay > Duration::from_secs(60));
    }

    #[test]
    fn decodes_percent_encoded_headers() {
        assert_eq!(decode_header("my%20proj%2Fx"), "my proj/x");
        assert_eq!(decode_header("plain"), "plain");
    }
}
