//! A connection to the daemon: correlated requests, plus events and output as they arrive.

use msd_protocol::{
    CreateParams, DetachReason, Endpoint, ErrorBody, ErrorCode, Event, Frame, FrameDecoder, Op,
    PROTOCOL_VERSION, ReplyBody, Request, Response, SessionInfo, encode, endpoint,
};
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, split};
use tokio::sync::{mpsc, oneshot};

trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Duplex for T {}
type Conn = Box<dyn Duplex>;

/// Output queued for the application, per session, before it is held back.
pub const DEFAULT_MAX_INCOMING_BYTES: usize = 8 * 1024 * 1024;

/// How [`Client::connect`] reaches the daemon.
#[derive(Debug, Clone)]
pub struct ConnectOptions {
    /// Start the daemon if it isn't running.
    pub spawn_if_missing: bool,
    /// The `msd` binary to start; defaults to the one next to this program.
    pub msd_path: Option<PathBuf>,
    /// Passed to a spawned daemon as `--idle-exit-secs`.
    pub idle_exit_secs: Option<u64>,
    /// Sent to the daemon in `hello`.
    pub client_name: String,
    /// How much output for one session may wait in [`Incoming`] before the client detaches
    /// that session on the application's behalf.
    pub max_incoming_bytes: usize,
}

impl Default for ConnectOptions {
    fn default() -> ConnectOptions {
        ConnectOptions {
            spawn_if_missing: false,
            msd_path: None,
            idle_exit_secs: None,
            client_name: "msctl".to_owned(),
            max_incoming_bytes: DEFAULT_MAX_INCOMING_BYTES,
        }
    }
}

/// Something the daemon sent that isn't the answer to a request.
#[derive(Debug, Clone, PartialEq)]
pub enum IncomingItem {
    Output {
        session: String,
        data: Vec<u8>,
    },
    /// Daemon events, and the `Detached { reason: Slow }` this library makes up when it
    /// detached a session itself because the application fell behind.
    Event(Event),
}

/// Why a client call failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum ClientError {
    /// No daemon is listening for this instance.
    NotRunning,
    /// The daemon speaks another protocol version.
    VersionMismatch {
        daemon: u32,
    },
    /// The daemon answered with an error.
    Daemon(ErrorBody),
    Io(io::Error),
    /// The connection closed before an answer came.
    Closed,
    /// The daemon's answer lacked what the request promises.
    Protocol(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::NotRunning => write!(f, "the daemon is not running"),
            ClientError::VersionMismatch { daemon } => {
                write!(
                    f,
                    "the daemon speaks protocol {daemon}, this client {PROTOCOL_VERSION}"
                )
            }
            ClientError::Daemon(e) => write!(f, "{}", e.message),
            ClientError::Io(e) => write!(f, "{e}"),
            ClientError::Closed => write!(f, "the connection closed"),
            ClientError::Protocol(what) => write!(f, "unexpected reply from the daemon: {what}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(e: io::Error) -> Self {
        ClientError::Io(e)
    }
}

/// Turns a daemon response into a result, mapping a version mismatch to its own error.
fn into_result(response: Response) -> Result<ReplyBody, ClientError> {
    if response.ok {
        return Ok(response.body);
    }
    match response.error {
        Some(e) if e.code == ErrorCode::VersionMismatch => Err(ClientError::VersionMismatch {
            daemon: response.body.protocol.unwrap_or(0),
        }),
        Some(e) => Err(ClientError::Daemon(e)),
        None => Err(ClientError::Daemon(ErrorBody {
            code: ErrorCode::Internal,
            message: "the daemon reported failure without a reason".into(),
        })),
    }
}

struct Waiter {
    reply: oneshot::Sender<Response>,
    /// Set for an `attach`: the session whose output flows again once the reply arrives.
    attach: Option<String>,
}

/// Waiting requests by id. `None` once the connection is closed.
type Pending = Mutex<Option<HashMap<u64, Waiter>>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct SessionQueue {
    /// Output delivered to `Incoming` and not yet taken by the application.
    bytes: usize,
    /// Over the limit: the session was detached and its output is dropped until `attach`.
    held_back: bool,
}

/// What the reader, the application and every `Client` clone share.
struct Shared {
    pending: Pending,
    next_id: AtomicU64,
    queues: Mutex<HashMap<String, SessionQueue>>,
    max_incoming_bytes: usize,
}

impl Shared {
    fn close(&self) {
        *lock(&self.pending) = None;
    }
}

/// The part of a client that ends the connection when the last clone goes.
struct Inner {
    shared: Arc<Shared>,
    /// Fully encoded frames for the one writer task.
    writer: mpsc::UnboundedSender<Vec<u8>>,
    reader: tokio::task::AbortHandle,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Ending the reader drops its half and its sender; the writer task then drains what is
        // queued and drops the other half, which closes the stream.
        self.reader.abort();
    }
}

/// A live connection to the daemon. Cheap to clone; clones share the connection, which
/// closes when the last one is dropped.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

/// Forgets a request's waiter if its future is dropped before the answer comes.
struct WaiterGuard<'a> {
    shared: &'a Shared,
    id: u64,
}

impl Drop for WaiterGuard<'_> {
    fn drop(&mut self) {
        if let Some(pending) = lock(&self.shared.pending).as_mut() {
            pending.remove(&self.id);
        }
    }
}

/// The output and events the daemon sends outside any request, taken one at a time.
pub struct Incoming {
    rx: mpsc::UnboundedReceiver<IncomingItem>,
    shared: Arc<Shared>,
}

impl Incoming {
    /// The next item, or `None` once the connection closes.
    pub async fn next(&mut self) -> Option<IncomingItem> {
        let item = self.rx.recv().await?;
        if let IncomingItem::Output { session, data } = &item
            && let Some(queue) = lock(&self.shared.queues).get_mut(session)
        {
            queue.bytes = queue.bytes.saturating_sub(data.len());
        }
        Some(item)
    }
}

/// Wraps a refusal so the message names the endpoint.
fn name_endpoint(e: io::Error, what: &str) -> io::Error {
    io::Error::new(e.kind(), format!("{what}: {e}"))
}

/// Connects and checks that the daemon on the other end is ours. Never creates anything.
async fn connect_endpoint(endpoint: &Endpoint) -> io::Result<Conn> {
    match endpoint {
        #[cfg(unix)]
        Endpoint::Unix(path) => {
            use std::os::fd::AsFd;
            let dir = path.parent().unwrap_or(path);
            msd_protocol::verify_socket_dir_at(dir)
                .map_err(|e| name_endpoint(e, &dir.display().to_string()))?;
            let stream = tokio::net::UnixStream::connect(path).await?;
            msd_protocol::verify_peer(stream.as_fd())
                .map_err(|e| name_endpoint(e, &path.display().to_string()))?;
            Ok(Box::new(stream))
        }
        #[cfg(windows)]
        Endpoint::Pipe(name) => {
            use std::os::windows::io::AsHandle;
            use tokio::net::windows::named_pipe::ClientOptions;
            const ERROR_PIPE_BUSY: i32 = 231;
            let deadline = std::time::Instant::now() + SPAWN_WAIT;
            loop {
                match ClientOptions::new().open(name) {
                    Ok(c) => {
                        msd_protocol::verify_peer(c.as_handle())
                            .map_err(|e| name_endpoint(e, name))?;
                        return Ok(Box::new(c));
                    }
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                        if std::time::Instant::now() >= deadline {
                            return Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                format!("{name}: every pipe instance stayed busy"),
                            ));
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        #[allow(unreachable_patterns)]
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "endpoint is for another platform",
        )),
    }
}

/// Nobody is serving the endpoint (as opposed to a refusal or a real failure).
fn is_not_running(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

/// How long a freshly spawned daemon has to start listening.
const SPAWN_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// If nothing listens this long after a spawn, spawn again once. A daemon that was exiting at
/// idle expiry when we connected can make the first spawn see `AlreadyRunning` and exit.
const RESPAWN_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

/// What the reader task needs besides the stream.
struct ReaderCtx {
    shared: Arc<Shared>,
    tx: mpsc::UnboundedSender<IncomingItem>,
    /// For the detach the reader sends itself when the application falls behind.
    writer: mpsc::UnboundedSender<Vec<u8>>,
}

impl ReaderCtx {
    /// Hands output to the application, or detaches the session if too much is waiting.
    fn output(&self, session: String, data: Vec<u8>) {
        if self.tx.is_closed() {
            // Nobody reads `Incoming` any more.
            return;
        }
        {
            let mut queues = lock(&self.shared.queues);
            let queue = queues.entry(session.clone()).or_default();
            if queue.held_back {
                return;
            }
            if queue.bytes + data.len() > self.shared.max_incoming_bytes {
                queue.held_back = true;
                drop(queues);
                self.detach_slow(session);
                return;
            }
            queue.bytes += data.len();
        }
        let _ = self.tx.send(IncomingItem::Output { session, data });
    }

    fn detach_slow(&self, session: String) {
        tracing::debug!(%session, "output queue over the limit, detaching");
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let request = Request {
            id,
            op: Op::Detach {
                name: session.clone(),
            },
        };
        let mut bytes = Vec::new();
        if let Ok(json) = serde_json::to_vec(&request)
            && encode(&Frame::Json(json), &mut bytes).is_ok()
        {
            // The reply has no waiter and is dropped.
            let _ = self.writer.send(bytes);
        }
        let _ = self.tx.send(IncomingItem::Event(Event::Detached {
            name: session,
            reason: DetachReason::Slow,
        }));
    }

    fn json(&self, json: &[u8]) {
        let value: serde_json::Value = match serde_json::from_slice(json) {
            Ok(v) => v,
            Err(e) => {
                tracing::debug!("skipping an unreadable message: {e}");
                return;
            }
        };
        if value.get("event").is_some() {
            match serde_json::from_value::<Event>(value) {
                Ok(Event::Unknown) => tracing::debug!("skipping an event of an unknown kind"),
                Ok(event) => {
                    let _ = self.tx.send(IncomingItem::Event(event));
                }
                Err(e) => tracing::debug!("skipping an unreadable event: {e}"),
            }
            return;
        }
        let id = value.get("id").and_then(serde_json::Value::as_u64);
        let response = match serde_json::from_value::<Response>(value) {
            Ok(r) => r,
            Err(e) => {
                // Still wake the caller, or it would wait for ever.
                let Some(id) = id else {
                    tracing::debug!("skipping an unreadable message: {e}");
                    return;
                };
                Response::err(id, ErrorCode::Internal, format!("unreadable reply: {e}"))
            }
        };
        let waiter = lock(&self.shared.pending)
            .as_mut()
            .and_then(|p| p.remove(&response.id));
        if let Some(waiter) = waiter {
            if response.ok
                && let Some(session) = &waiter.attach
            {
                // Output sent after this reply (the seed first) is wanted again.
                lock(&self.shared.queues)
                    .entry(session.clone())
                    .or_default()
                    .held_back = false;
            }
            let _ = waiter.reply.send(response);
        }
    }
}

async fn read_loop(mut reader: tokio::io::ReadHalf<Conn>, ctx: ReaderCtx) {
    let mut decoder = FrameDecoder::new();
    let mut buf = vec![0u8; 64 * 1024];
    'outer: loop {
        let n = match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        decoder.push(&buf[..n]);
        loop {
            let frame = match decoder.next_frame() {
                Ok(Some(f)) => f,
                Ok(None) => break,
                Err(_) => break 'outer,
            };
            match frame {
                Frame::Output { session, data } => ctx.output(session, data),
                Frame::Input { .. } => break 'outer,
                Frame::Json(json) => ctx.json(&json),
            }
        }
    }
    // Dropping the senders wakes every waiter with `Closed`.
    ctx.shared.close();
}

/// The only task that writes to the stream, so a frame is never cut short by a dropped future.
async fn write_loop(
    mut writer: tokio::io::WriteHalf<Conn>,
    mut frames: mpsc::UnboundedReceiver<Vec<u8>>,
    shared: Arc<Shared>,
    reader: tokio::task::AbortHandle,
) {
    while let Some(bytes) = frames.recv().await {
        if writer.write_all(&bytes).await.is_err() || writer.flush().await.is_err() {
            shared.close();
            reader.abort();
            return;
        }
    }
}

fn encode_frame(frame: &Frame) -> Result<Vec<u8>, ClientError> {
    let mut bytes = Vec::new();
    encode(frame, &mut bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    Ok(bytes)
}

fn need<T>(value: Option<T>, what: &str) -> Result<T, ClientError> {
    value.ok_or_else(|| ClientError::Protocol(format!("no {what}")))
}

impl Client {
    /// Connects to the instance's daemon and says hello, starting the daemon first if asked to.
    pub async fn connect(
        instance: &str,
        opts: ConnectOptions,
    ) -> Result<(Client, Incoming), ClientError> {
        let endpoint = endpoint(instance)?;
        Client::connect_to(instance, &endpoint, opts).await
    }

    /// Like [`Client::connect`] with an explicit endpoint for `instance`.
    ///
    /// A folder or daemon that isn't ours is refused with `PermissionDenied`, without
    /// starting anything.
    pub async fn connect_to(
        instance: &str,
        endpoint: &Endpoint,
        opts: ConnectOptions,
    ) -> Result<(Client, Incoming), ClientError> {
        Client::connect_timed(instance, endpoint, opts, SPAWN_WAIT, RESPAWN_AFTER).await
    }

    async fn connect_timed(
        instance: &str,
        endpoint: &Endpoint,
        opts: ConnectOptions,
        spawn_wait: std::time::Duration,
        respawn_after: std::time::Duration,
    ) -> Result<(Client, Incoming), ClientError> {
        let mut spawned_at: Option<std::time::Instant> = None;
        let mut respawned = false;
        let conn = loop {
            match connect_endpoint(endpoint).await {
                Ok(c) => break c,
                Err(e) if is_not_running(&e) => {
                    if !opts.spawn_if_missing {
                        return Err(ClientError::NotRunning);
                    }
                    let path = match &opts.msd_path {
                        Some(p) => p.clone(),
                        None => crate::daemon_start::default_msd_path()?,
                    };
                    match spawned_at {
                        None => {
                            crate::daemon_start::spawn_daemon(
                                &path,
                                instance,
                                opts.idle_exit_secs,
                            )?;
                            spawned_at = Some(std::time::Instant::now());
                        }
                        Some(t) if t.elapsed() > spawn_wait => {
                            return Err(ClientError::NotRunning);
                        }
                        Some(t) if !respawned && t.elapsed() > respawn_after => {
                            respawned = true;
                            crate::daemon_start::spawn_daemon(
                                &path,
                                instance,
                                opts.idle_exit_secs,
                            )?;
                        }
                        Some(_) => {}
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
                Err(e) => return Err(e.into()),
            }
        };
        let (client, incoming) = Client::start(conn, opts.max_incoming_bytes);
        client
            .request(Op::Hello {
                protocol: PROTOCOL_VERSION,
                client: opts.client_name,
            })
            .await?;
        Ok((client, incoming))
    }

    /// Starts the reader and writer tasks over an open stream.
    fn start(conn: Conn, max_incoming_bytes: usize) -> (Client, Incoming) {
        let (reader, writer) = split(conn);
        let shared = Arc::new(Shared {
            pending: Mutex::new(Some(HashMap::new())),
            next_id: AtomicU64::new(1),
            queues: Mutex::new(HashMap::new()),
            max_incoming_bytes,
        });
        let (tx, rx) = mpsc::unbounded_channel();
        let (frames_tx, frames_rx) = mpsc::unbounded_channel();
        let reader = tokio::spawn(read_loop(
            reader,
            ReaderCtx {
                shared: shared.clone(),
                tx,
                writer: frames_tx.clone(),
            },
        ))
        .abort_handle();
        tokio::spawn(write_loop(
            writer,
            frames_rx,
            shared.clone(),
            reader.clone(),
        ));
        let client = Client {
            inner: Arc::new(Inner {
                shared: shared.clone(),
                writer: frames_tx,
                reader,
            }),
        };
        (client, Incoming { rx, shared })
    }

    fn enqueue(&self, bytes: Vec<u8>) -> Result<(), ClientError> {
        self.inner
            .writer
            .send(bytes)
            .map_err(|_| ClientError::Closed)
    }

    /// Sends a request and waits for its answer.
    ///
    /// Cancel-safe: the frame is queued whole before the first wait, so dropping the future
    /// either sends nothing or sends the request and discards the answer.
    pub async fn request(&self, op: Op) -> Result<ReplyBody, ClientError> {
        let shared = &self.inner.shared;
        let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
        let attach = match &op {
            Op::Attach { name, .. } => Some(name.clone()),
            _ => None,
        };
        let json = serde_json::to_vec(&Request { id, op })
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let bytes = encode_frame(&Frame::Json(json))?;
        let (reply, answer) = oneshot::channel();
        match lock(&shared.pending).as_mut() {
            Some(pending) => {
                pending.insert(id, Waiter { reply, attach });
            }
            None => return Err(ClientError::Closed),
        }
        let _guard = WaiterGuard { shared, id };
        self.enqueue(bytes)?;
        match answer.await {
            Ok(response) => into_result(response),
            Err(_) => Err(ClientError::Closed),
        }
    }

    /// Queues keystrokes for a session. There is no reply.
    pub fn input(&self, session: &str, data: &[u8]) -> Result<(), ClientError> {
        self.enqueue(encode_frame(&Frame::Input {
            session: session.to_owned(),
            data: data.to_vec(),
        })?)
    }

    /// Starts a session.
    pub async fn create(&self, params: CreateParams) -> Result<SessionInfo, ClientError> {
        need(self.request(Op::Create(params)).await?.session, "session")
    }

    pub async fn list(&self) -> Result<Vec<SessionInfo>, ClientError> {
        need(self.request(Op::List).await?.sessions, "session list")
    }

    /// Starts output for a session: the seed first, then live output. With a size, the
    /// session is resized to it. Also lets a session this library detached for being slow
    /// deliver output again.
    pub async fn attach(
        &self,
        name: &str,
        size: Option<(u16, u16)>,
    ) -> Result<SessionInfo, ClientError> {
        let reply = self
            .request(Op::Attach {
                name: name.to_owned(),
                cols: size.map(|s| s.0),
                rows: size.map(|s| s.1),
            })
            .await?;
        need(reply.session, "session")
    }

    pub async fn detach(&self, name: &str) -> Result<(), ClientError> {
        self.request(Op::Detach {
            name: name.to_owned(),
        })
        .await
        .map(drop)
    }

    pub async fn kill(&self, name: &str) -> Result<(), ClientError> {
        self.request(Op::Kill {
            name: name.to_owned(),
        })
        .await
        .map(drop)
    }

    /// Ends the session's process tree but keeps the session and its screen.
    pub async fn terminate(&self, name: &str) -> Result<(), ClientError> {
        self.request(Op::Terminate {
            name: name.to_owned(),
        })
        .await
        .map(drop)
    }

    pub async fn respawn(
        &self,
        name: &str,
        cwd: Option<String>,
        argv: Option<Vec<String>>,
    ) -> Result<SessionInfo, ClientError> {
        let reply = self
            .request(Op::Respawn {
                name: name.to_owned(),
                cwd,
                argv,
            })
            .await?;
        need(reply.session, "session")
    }

    pub async fn resize(&self, name: &str, cols: u16, rows: u16) -> Result<(), ClientError> {
        self.request(Op::Resize {
            name: name.to_owned(),
            cols,
            rows,
        })
        .await
        .map(drop)
    }

    pub async fn interrupt(&self, name: &str) -> Result<(), ClientError> {
        self.request(Op::Interrupt {
            name: name.to_owned(),
        })
        .await
        .map(drop)
    }

    /// Merges labels in; an empty value removes the key.
    pub async fn set_labels(
        &self,
        name: &str,
        labels: BTreeMap<String, String>,
    ) -> Result<SessionInfo, ClientError> {
        let reply = self
            .request(Op::SetLabels {
                name: name.to_owned(),
                labels,
            })
            .await?;
        need(reply.session, "session")
    }

    /// The session's screen as text, with its scrollback if `history`.
    pub async fn capture(&self, name: &str, history: bool) -> Result<String, ClientError> {
        let reply = self
            .request(Op::Capture {
                name: name.to_owned(),
                history,
            })
            .await?;
        need(reply.text, "text")
    }

    /// Asks for lifecycle events on [`Incoming`].
    pub async fn subscribe(&self) -> Result<(), ClientError> {
        self.request(Op::Subscribe).await.map(drop)
    }

    /// Stops the daemon and every session. The daemon may close the connection as it goes.
    pub async fn shutdown(&self) -> Result<(), ClientError> {
        match self.request(Op::Shutdown).await {
            Ok(_) | Err(ClientError::Closed) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_mismatch_response_maps_to_its_own_error() {
        let response = Response {
            id: 1,
            ok: false,
            body: ReplyBody {
                protocol: Some(1),
                ..Default::default()
            },
            error: Some(ErrorBody {
                code: ErrorCode::VersionMismatch,
                message: "no".into(),
            }),
        };
        assert!(matches!(
            into_result(response),
            Err(ClientError::VersionMismatch { daemon: 1 })
        ));
    }

    #[tokio::test]
    async fn dropping_the_last_client_closes_its_connection() {
        let (ours, mut theirs) = tokio::io::duplex(64);
        let (client, _incoming) = Client::start(Box::new(ours), 1024);
        let other = client.clone();
        drop(client);
        let mut buf = [0u8; 8];
        // A clone keeps the connection open.
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(200), theirs.read(&mut buf))
                .await
                .is_err()
        );
        drop(other);
        let n = tokio::time::timeout(std::time::Duration::from_secs(2), theirs.read(&mut buf))
            .await
            .expect("the stream should close")
            .unwrap();
        assert_eq!(n, 0);
    }

    /// Reads one frame from the fake daemon's end.
    async fn read_frame(theirs: &mut tokio::io::DuplexStream, dec: &mut FrameDecoder) -> Frame {
        loop {
            if let Some(f) = dec.next_frame().unwrap() {
                return f;
            }
            let mut buf = [0u8; 4096];
            let n = theirs.read(&mut buf).await.unwrap();
            assert!(n > 0, "closed");
            dec.push(&buf[..n]);
        }
    }

    async fn send_frame(theirs: &mut tokio::io::DuplexStream, frame: &Frame) {
        theirs
            .write_all(&encode_frame(frame).unwrap())
            .await
            .unwrap();
    }

    fn json_frame(text: &str) -> Frame {
        Frame::Json(text.as_bytes().to_vec())
    }

    #[tokio::test]
    async fn unknown_events_reasons_and_codes_are_skipped_not_fatal() {
        let (ours, mut theirs) = tokio::io::duplex(1 << 16);
        let (client, mut incoming) = Client::start(Box::new(ours), 1 << 20);
        send_frame(
            &mut theirs,
            &json_frame(r#"{"event":"from_the_future","x":1}"#),
        )
        .await;
        send_frame(
            &mut theirs,
            &json_frame(r#"{"event":"detached","name":"a","reason":"newer"}"#),
        )
        .await;
        send_frame(&mut theirs, &json_frame(r#"{"event":"exited"}"#)).await;
        send_frame(&mut theirs, &json_frame("[1,2,3]")).await;
        send_frame(
            &mut theirs,
            &json_frame(r#"{"event":"exited","name":"b","code":3}"#),
        )
        .await;
        // The unreadable event is skipped; the unknown reason arrives as `Unknown`.
        assert_eq!(
            incoming.next().await,
            Some(IncomingItem::Event(Event::Detached {
                name: "a".into(),
                reason: DetachReason::Unknown
            }))
        );
        assert_eq!(
            incoming.next().await,
            Some(IncomingItem::Event(Event::Exited {
                name: "b".into(),
                code: Some(3)
            }))
        );
        // And the connection still answers requests, even with an unknown error code.
        let call = tokio::spawn({
            let client = client.clone();
            async move { client.list().await }
        });
        let mut dec = FrameDecoder::new();
        let Frame::Json(req) = read_frame(&mut theirs, &mut dec).await else {
            panic!("json expected");
        };
        let id = serde_json::from_slice::<Request>(&req).unwrap().id;
        send_frame(
            &mut theirs,
            &json_frame(&format!(
                r#"{{"id":{id},"ok":false,"error":{{"code":"newer_code","message":"m"}}}}"#
            )),
        )
        .await;
        let err = call.await.unwrap().unwrap_err();
        assert!(
            matches!(
                err,
                ClientError::Daemon(ErrorBody {
                    code: ErrorCode::Unknown,
                    ..
                })
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn an_unparseable_reply_still_wakes_its_caller() {
        let (ours, mut theirs) = tokio::io::duplex(1 << 16);
        let (client, _incoming) = Client::start(Box::new(ours), 1 << 20);
        let call = tokio::spawn({
            let client = client.clone();
            async move { client.list().await }
        });
        let mut dec = FrameDecoder::new();
        let Frame::Json(req) = read_frame(&mut theirs, &mut dec).await else {
            panic!("json expected");
        };
        let id = serde_json::from_slice::<Request>(&req).unwrap().id;
        send_frame(
            &mut theirs,
            &json_frame(&format!(r#"{{"id":{id},"ok":"yes"}}"#)),
        )
        .await;
        let err = call.await.unwrap().unwrap_err();
        assert!(matches!(err, ClientError::Daemon(_)), "{err:?}");
    }

    #[tokio::test]
    async fn a_dropped_request_leaves_a_whole_frame_and_the_next_one_works() {
        let (ours, mut theirs) = tokio::io::duplex(1 << 16);
        let (client, _incoming) = Client::start(Box::new(ours), 1 << 20);
        // Dropped right after it was queued: the frame must still arrive whole.
        let dropped = tokio::time::timeout(std::time::Duration::ZERO, client.list()).await;
        assert!(dropped.is_err());
        client.input("s", b"typed").unwrap();
        let mut dec = FrameDecoder::new();
        assert!(matches!(
            read_frame(&mut theirs, &mut dec).await,
            Frame::Json(_)
        ));
        assert_eq!(
            read_frame(&mut theirs, &mut dec).await,
            Frame::Input {
                session: "s".into(),
                data: b"typed".to_vec()
            }
        );
    }

    #[tokio::test]
    async fn output_over_the_limit_detaches_and_holds_back_until_attach() {
        let (ours, mut theirs) = tokio::io::duplex(1 << 20);
        let (client, mut incoming) = Client::start(Box::new(ours), 100);
        let out = |s: &str, n: usize| Frame::Output {
            session: s.into(),
            data: vec![b'x'; n],
        };
        send_frame(&mut theirs, &out("a", 60)).await;
        send_frame(&mut theirs, &out("a", 60)).await;
        send_frame(&mut theirs, &out("a", 5)).await;
        send_frame(&mut theirs, &out("b", 60)).await;
        let mut dec = FrameDecoder::new();
        let Frame::Json(detach) = read_frame(&mut theirs, &mut dec).await else {
            panic!("a detach was expected");
        };
        let detach: Request = serde_json::from_slice(&detach).unwrap();
        assert_eq!(detach.op, Op::Detach { name: "a".into() });
        assert!(matches!(
            incoming.next().await,
            Some(IncomingItem::Output { session, .. }) if session == "a"
        ));
        assert_eq!(
            incoming.next().await,
            Some(IncomingItem::Event(Event::Detached {
                name: "a".into(),
                reason: DetachReason::Slow
            }))
        );
        // The other session was unaffected, and the dropped output of "a" never shows.
        assert!(matches!(
            incoming.next().await,
            Some(IncomingItem::Output { session, .. }) if session == "b"
        ));
        // Re-attaching lets "a" flow again, seed first.
        let attach = tokio::spawn({
            let client = client.clone();
            async move { client.attach("a", None).await }
        });
        let Frame::Json(req) = read_frame(&mut theirs, &mut dec).await else {
            panic!("json expected");
        };
        let id = serde_json::from_slice::<Request>(&req).unwrap().id;
        let info = serde_json::json!({
            "name":"a","labels":{},"cwd":"/","argv":["x"],"pid":1,"created":1,
            "last_activity":1,"cols":80,"rows":24
        });
        send_frame(
            &mut theirs,
            &json_frame(&format!(r#"{{"id":{id},"ok":true,"session":{info}}}"#)),
        )
        .await;
        send_frame(&mut theirs, &out("a", 7)).await;
        attach.await.unwrap().unwrap();
        assert!(matches!(
            incoming.next().await,
            Some(IncomingItem::Output { session, data }) if session == "a" && data.len() == 7
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn connect_respawns_once_when_nothing_listens() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("msctl-respawn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let log = dir.join("spawns");
        let script = dir.join("fake-msd");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho x >> '{}'\nexit 0\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let instance = format!("respawn-{}", std::process::id());
        let endpoint = Endpoint::Unix(dir.join("no-such.sock"));
        let opts = ConnectOptions {
            spawn_if_missing: true,
            msd_path: Some(script),
            ..Default::default()
        };
        let result = Client::connect_timed(
            &instance,
            &endpoint,
            opts,
            std::time::Duration::from_millis(900),
            std::time::Duration::from_millis(300),
        )
        .await;
        assert!(matches!(result, Err(ClientError::NotRunning)));
        let spawns = std::fs::read_to_string(&log).unwrap().lines().count();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(spawns, 2, "one spawn, then exactly one respawn");
    }

    #[test]
    fn other_errors_and_successes_pass_through() {
        let err = Response::err(2, ErrorCode::NotFound, "gone");
        assert!(matches!(
            into_result(err),
            Err(ClientError::Daemon(ErrorBody {
                code: ErrorCode::NotFound,
                ..
            }))
        ));
        let ok = Response::ok(3, ReplyBody::default());
        assert!(into_result(ok).is_ok());
    }
}
