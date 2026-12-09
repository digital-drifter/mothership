//! The per-connection write queue. One writer task drains it onto the socket.

use msd_protocol::{Frame, encode};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

/// Seed and output frames carry at most this much terminal data.
const CHUNK: usize = 1024 * 1024;

struct Item {
    bytes: Vec<u8>,
    /// How much of the output limit this item holds until it is written.
    counted: usize,
}

/// The sending side. Cheap to clone.
#[derive(Clone)]
pub struct Outbox {
    tx: mpsc::UnboundedSender<Item>,
    queued: Arc<AtomicUsize>,
    limit: usize,
}

/// The receiving side, owned by the writer task.
pub struct OutboxReceiver {
    rx: mpsc::UnboundedReceiver<Item>,
    queued: Arc<AtomicUsize>,
}

/// The connection fell more than the limit behind on live output.
#[derive(Debug, PartialEq, Eq)]
pub struct Overflow;

impl Outbox {
    /// A queue that holds at most `limit` bytes of live output.
    pub fn new(limit: usize) -> (Outbox, OutboxReceiver) {
        let (tx, rx) = mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        (
            Outbox {
                tx,
                queued: queued.clone(),
                limit,
            },
            OutboxReceiver { rx, queued },
        )
    }

    fn push(&self, frame: &Frame, counted: usize) -> bool {
        let mut bytes = Vec::new();
        if encode(frame, &mut bytes).is_err() {
            return false;
        }
        self.tx.send(Item { bytes, counted }).is_ok()
    }

    /// Queues a JSON message. False if the connection is gone. Never counted against the limit.
    pub fn send_json(&self, json: Vec<u8>) -> bool {
        self.push(&Frame::Json(json), 0)
    }

    /// Queues a seed in frames of at most 1 MiB. Not counted.
    pub fn send_seed(&self, session: &str, data: &[u8]) -> bool {
        if data.is_empty() {
            return self.push(
                &Frame::Output {
                    session: session.to_owned(),
                    data: Vec::new(),
                },
                0,
            );
        }
        data.chunks(CHUNK).all(|chunk| {
            self.push(
                &Frame::Output {
                    session: session.to_owned(),
                    data: chunk.to_vec(),
                },
                0,
            )
        })
    }

    /// Queues live output, counted until written. Fails when the limit would be exceeded.
    pub fn try_send_output(&self, session: &str, data: &[u8]) -> Result<(), Overflow> {
        let total = data.len();
        let before = self.queued.fetch_add(total, Ordering::SeqCst);
        if before + total > self.limit {
            self.queued.fetch_sub(total, Ordering::SeqCst);
            return Err(Overflow);
        }
        for chunk in data.chunks(CHUNK) {
            let frame = Frame::Output {
                session: session.to_owned(),
                data: chunk.to_vec(),
            };
            let mut bytes = Vec::new();
            if encode(&frame, &mut bytes).is_err()
                || self
                    .tx
                    .send(Item {
                        bytes,
                        counted: chunk.len(),
                    })
                    .is_err()
            {
                // The writer is gone, so nothing will release these bytes.
                self.queued.fetch_sub(chunk.len(), Ordering::SeqCst);
            }
        }
        Ok(())
    }

    /// True once the writer has gone, so nothing queued will ever be sent.
    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    /// Output bytes queued and not yet written.
    pub fn queued(&self) -> usize {
        self.queued.load(Ordering::SeqCst)
    }
}

impl OutboxReceiver {
    /// Writes everything queued to `out` until every sender is dropped and the queue is empty.
    pub async fn run<W: AsyncWrite + Unpin>(mut self, mut out: W) -> io::Result<()> {
        while let Some(item) = self.rx.recv().await {
            let result = out.write_all(&item.bytes).await;
            self.queued.fetch_sub(item.counted, Ordering::SeqCst);
            result?;
        }
        out.flush().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use msd_protocol::FrameDecoder;

    #[tokio::test]
    async fn output_over_the_limit_overflows_and_release_frees_it() {
        let (outbox, rx) = Outbox::new(10);
        assert_eq!(outbox.try_send_output("a", &[1; 8]), Ok(()));
        assert_eq!(outbox.try_send_output("a", &[1; 8]), Err(Overflow));
        assert_eq!(outbox.queued(), 8);
        let mut written = Vec::new();
        drop(outbox);
        rx.run(&mut written).await.unwrap();
        let mut dec = FrameDecoder::new();
        dec.push(&written);
        assert!(matches!(
            dec.next_frame().unwrap(),
            Some(Frame::Output { .. })
        ));
    }

    #[tokio::test]
    async fn seed_is_split_into_megabyte_frames_and_not_counted() {
        let (outbox, rx) = Outbox::new(1);
        assert!(outbox.send_seed("s", &vec![b'x'; 2 * CHUNK + 5]));
        assert_eq!(outbox.queued(), 0);
        drop(outbox);
        let mut written = Vec::new();
        rx.run(&mut written).await.unwrap();
        let mut dec = FrameDecoder::new();
        dec.push(&written);
        let mut sizes = Vec::new();
        while let Some(Frame::Output { data, .. }) = dec.next_frame().unwrap() {
            sizes.push(data.len());
        }
        assert_eq!(sizes, vec![CHUNK, CHUNK, 5]);
    }

    #[tokio::test]
    async fn send_fails_once_the_writer_is_gone() {
        let (outbox, rx) = Outbox::new(100);
        drop(rx);
        assert!(!outbox.send_json(b"{}".to_vec()));
    }
}
