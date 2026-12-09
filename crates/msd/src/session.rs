//! One session: a program on a PTY, its emulator, and the clients attached to it.
//!
//! A tokio task (the actor) owns everything mutable. Other code talks to it through
//! `SessionHandle`, which only sends commands. Three helpers run beside it:
//!
//! - a reader thread blocks on the PTY and sends chunks over a bounded channel;
//! - a writer thread owns the PTY's input, so a child that stops reading can't stall the
//!   actor (input, query replies and the interrupt byte all go through it);
//! - exit is noticed by the actor itself, polling `ProcessTree::try_wait` every `TICK`
//!   and at PTY end-of-file. A waiter thread blocked in `wait()` would hold the tree, and
//!   `kill_tree` needs `&mut` too, so the tree stays here. Killing (which can take seconds)
//!   moves the tree into `spawn_blocking` for the duration.

use crate::config::Config;
use crate::outbox::{Outbox, Overflow};
use crate::spawn::{ProcessTree, SpawnError, SpawnSpec, spawn};
use crate::terminal::Terminal;
use msd_protocol::{
    DetachReason, ErrorBody, ErrorCode, Event, ExitInfo, ReplyBody, Response, SessionInfo,
    validate::{validate_labels, validate_name, validate_size},
};
use portable_pty::{MasterPty, PtySize};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, mpsc, oneshot};

/// How often the actor checks whether the program has exited.
const TICK: Duration = Duration::from_millis(50);
/// After the program exits, output that was already written is still drained. The session
/// counts as exited at end-of-file, or once the PTY has been quiet this long (ConPTY doesn't
/// always close its pipe when the child exits).
const QUIET: Duration = Duration::from_millis(250);
const READ_CHUNK: usize = 64 * 1024;

enum Cmd {
    Attach {
        id: u64,
        conn_id: u64,
        outbox: Outbox,
        size: Option<(u16, u16)>,
        done: oneshot::Sender<SessionInfo>,
    },
    Detach(u64),
    Input(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
        done: oneshot::Sender<()>,
    },
    Interrupt,
    SetLabels {
        labels: BTreeMap<String, String>,
        done: oneshot::Sender<Result<SessionInfo, ErrorBody>>,
    },
    Respawn {
        cwd: Option<String>,
        argv: Option<Vec<String>>,
        done: oneshot::Sender<Result<SessionInfo, ErrorBody>>,
    },
    Capture {
        history: bool,
        done: oneshot::Sender<String>,
    },
    Kill(oneshot::Sender<()>),
    Terminate(oneshot::Sender<()>),
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn gone() -> ErrorBody {
    ErrorBody {
        code: ErrorCode::NotFound,
        message: "the session has ended".into(),
    }
}

fn invalid(message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: ErrorCode::Invalid,
        message: message.into(),
    }
}

fn spawn_failed(argv: &[String], e: &SpawnError) -> ErrorBody {
    let program = argv.first().map(String::as_str).unwrap_or("");
    let message = match e {
        SpawnError::NotFound { .. } => e.to_string(),
        SpawnError::Io(io) => format!("cannot start {program}: {io}"),
    };
    ErrorBody {
        code: ErrorCode::SpawnFailed,
        message,
    }
}

fn event_json(event: &Event) -> Vec<u8> {
    serde_json::to_vec(event).unwrap_or_default()
}

/// A cheap handle to a session's actor.
#[derive(Clone)]
pub struct SessionHandle {
    tx: mpsc::UnboundedSender<Cmd>,
    /// The actor refreshes this after every change, so `info` never waits on a busy session.
    info: Arc<Mutex<SessionInfo>>,
}

/// Starts a session: validates, spawns the program and the actor task. Needs a tokio runtime.
/// `events` receives `Exited` when the program ends.
pub fn start_session(
    params: msd_protocol::CreateParams,
    cfg: &Config,
    events: broadcast::Sender<Event>,
) -> Result<SessionHandle, ErrorBody> {
    validate_name(&params.name).map_err(invalid)?;
    validate_labels(&params.labels).map_err(invalid)?;
    validate_size(params.cols, params.rows).map_err(invalid)?;
    if params.argv.is_empty() {
        return Err(invalid("argv must not be empty"));
    }
    let pty = launch(&SpawnSpec {
        cwd: PathBuf::from(&params.cwd),
        argv: params.argv.clone(),
        env: params.env.clone(),
        cols: params.cols,
        rows: params.rows,
    })
    .map_err(|e| spawn_failed(&params.argv, &e))?;
    let now = now_secs();
    let info = SessionInfo {
        name: params.name,
        labels: params.labels,
        cwd: params.cwd,
        argv: params.argv,
        pid: pty.pid,
        created: now,
        last_activity: now,
        cols: params.cols,
        rows: params.rows,
        exit: None,
    };
    let shared = Arc::new(Mutex::new(info.clone()));
    let (tx, cmds) = mpsc::unbounded_channel();
    let actor = Actor {
        terminal: Terminal::new(info.cols, info.rows, cfg.scrollback_lines),
        info,
        env: params.env,
        pty,
        subs: Vec::new(),
        draining: None,
        shared: shared.clone(),
        events,
    };
    tokio::spawn(actor.run(cmds));
    Ok(SessionHandle { tx, info: shared })
}

impl SessionHandle {
    async fn ask<T>(&self, make: impl FnOnce(oneshot::Sender<T>) -> Cmd) -> Result<T, ErrorBody> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(make(tx)).map_err(|_| gone())?;
        rx.await.map_err(|_| gone())
    }

    /// The session as `list` shows it. A snapshot, so it answers even while output floods in.
    pub fn info(&self) -> SessionInfo {
        lock(&self.info).clone()
    }

    /// Replies to request `id` on `outbox`, then sends the seed, then subscribes `outbox`
    /// (or, for an exited session, sends the `Exited` event instead), all in one actor step.
    pub async fn attach(
        &self,
        id: u64,
        conn_id: u64,
        outbox: Outbox,
        size: Option<(u16, u16)>,
    ) -> Result<SessionInfo, ErrorBody> {
        self.ask(|done| Cmd::Attach {
            id,
            conn_id,
            outbox,
            size,
            done,
        })
        .await
    }

    pub async fn detach(&self, conn_id: u64) {
        let _ = self.tx.send(Cmd::Detach(conn_id));
    }

    /// Queues keystrokes for the program. Never blocks.
    pub fn input(&self, data: Vec<u8>) {
        let _ = self.tx.send(Cmd::Input(data));
    }

    pub async fn resize(&self, cols: u16, rows: u16) -> Result<(), ErrorBody> {
        self.ask(|done| Cmd::Resize { cols, rows, done }).await
    }

    pub async fn interrupt(&self) {
        let _ = self.tx.send(Cmd::Interrupt);
    }

    pub async fn set_labels(
        &self,
        labels: BTreeMap<String, String>,
    ) -> Result<SessionInfo, ErrorBody> {
        self.ask(|done| Cmd::SetLabels { labels, done }).await?
    }

    pub async fn respawn(
        &self,
        cwd: Option<String>,
        argv: Option<Vec<String>>,
    ) -> Result<SessionInfo, ErrorBody> {
        self.ask(|done| Cmd::Respawn { cwd, argv, done }).await?
    }

    pub async fn capture(&self, history: bool) -> Result<String, ErrorBody> {
        self.ask(|done| Cmd::Capture { history, done }).await
    }

    /// Ends the process tree but keeps the session, its screen and its clients. Does nothing
    /// if the program has already exited.
    pub async fn terminate(&self) {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Cmd::Terminate(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    /// Ends the process tree, tells attached clients `detached{killed}` and ends the actor.
    pub async fn kill(&self) {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Cmd::Kill(tx)).is_ok() {
            let _ = rx.await;
        }
    }
}

/// A running program and the plumbing around its PTY.
///
/// Field order matters: `chunks` drops before anything else, so a reader blocked on a full
/// channel is released before the master closes. Closing a ConPTY master can wait for the
/// output pipe to drain (older Windows), which would otherwise deadlock with that reader.
struct Pty {
    chunks: mpsc::Receiver<Vec<u8>>,
    /// Feeds the writer thread.
    writer: std_mpsc::Sender<Vec<u8>>,
    /// Taken while it is being killed.
    tree: Option<ProcessTree>,
    pid: u32,
    reader_done: bool,
    /// Closed on a helper thread by `Drop`, since closing can block.
    master: Option<Box<dyn MasterPty + Send>>,
}

impl Drop for Pty {
    fn drop(&mut self) {
        if let Some(master) = self.master.take() {
            // `chunks` drops as soon as this returns, which frees the reader the close may wait on.
            std::thread::spawn(move || drop(master));
        }
    }
}

impl Pty {
    fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.writer.send(bytes);
        }
    }
}

fn launch(spec: &SpawnSpec) -> Result<Pty, SpawnError> {
    let spawned = spawn(spec)?;
    let (chunk_tx, chunks) = mpsc::channel::<Vec<u8>>(64);
    let mut reader = spawned.reader;
    std::thread::spawn(move || {
        let mut buf = vec![0u8; READ_CHUNK];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if chunk_tx.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                // Linux reports a closed PTY as EIO.
                Err(_) => break,
            }
        }
    });
    let (writer, input) = std_mpsc::channel::<Vec<u8>>();
    let mut out = spawned.writer;
    std::thread::spawn(move || {
        while let Ok(bytes) = input.recv() {
            if out.write_all(&bytes).and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    });
    Ok(Pty {
        master: Some(spawned.master),
        writer,
        pid: spawned.tree.pid(),
        tree: Some(spawned.tree),
        chunks,
        reader_done: false,
    })
}

struct Sub {
    conn_id: u64,
    outbox: Outbox,
}

struct Actor {
    info: SessionInfo,
    env: BTreeMap<String, String>,
    terminal: Terminal,
    pty: Pty,
    subs: Vec<Sub>,
    /// The program has exited (with this code) but its last output may still be arriving.
    draining: Option<(Option<i32>, Instant)>,
    shared: Arc<Mutex<SessionInfo>>,
    events: broadcast::Sender<Event>,
}

/// Polls a future, turning a panic inside it into an `Err`.
struct CatchUnwind<F>(std::pin::Pin<Box<F>>);

impl<F: std::future::Future> std::future::Future for CatchUnwind<F> {
    type Output = std::thread::Result<F::Output>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        use std::task::Poll;
        let polled =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.0.as_mut().poll(cx)));
        match polled {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(value)) => Poll::Ready(Ok(value)),
            Err(panic) => Poll::Ready(Err(panic)),
        }
    }
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}

/// With the `testing` feature, input of exactly this makes the session's actor panic.
#[cfg(feature = "testing")]
pub const TEST_PANIC_INPUT: &[u8] = b"\0msd-test-panic\0";

impl Actor {
    /// Runs the session. A panic in the actor must not leave the session listed as running
    /// with nobody serving it, so it is caught and turned into an exit.
    async fn run(mut self, mut cmds: mpsc::UnboundedReceiver<Cmd>) {
        let outcome = CatchUnwind(Box::pin(self.event_loop(&mut cmds))).await;
        if let Err(panic) = outcome {
            tracing::error!(
                name = %self.info.name,
                "session actor panicked: {}",
                panic_message(panic.as_ref())
            );
            self.draining = None;
            if self.info.exit.is_none() {
                self.finish_exit(None);
            }
            self.stop_process().await;
        }
    }

    async fn event_loop(&mut self, cmds: &mut mpsc::UnboundedReceiver<Cmd>) {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Some(cmd) => {
                        if self.handle(cmd).await {
                            return;
                        }
                    }
                    // Every handle is gone: nobody can reach this session any more.
                    None => {
                        self.stop_process().await;
                        return;
                    }
                },
                chunk = self.pty.chunks.recv(), if !self.pty.reader_done => match chunk {
                    Some(chunk) => self.on_output(&chunk),
                    None => self.on_eof(),
                },
                _ = tick.tick(), if self.info.exit.is_none() => self.poll_exit(),
            }
        }
    }

    fn publish(&self) {
        *lock(&self.shared) = self.info.clone();
    }

    /// True when the actor should end.
    async fn handle(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Attach {
                id,
                conn_id,
                outbox,
                size,
                done,
            } => {
                if let Some((cols, rows)) = size {
                    self.apply_size(cols, rows);
                }
                let reply = Response::ok(
                    id,
                    ReplyBody {
                        session: Some(self.info.clone()),
                        ..Default::default()
                    },
                );
                outbox.send_json(serde_json::to_vec(&reply).unwrap_or_default());
                outbox.send_seed(&self.info.name, &self.terminal.seed());
                match &self.info.exit {
                    Some(exit) => {
                        outbox.send_json(event_json(&Event::Exited {
                            name: self.info.name.clone(),
                            code: exit.code,
                        }));
                    }
                    None => {
                        self.subs.retain(|s| s.conn_id != conn_id);
                        self.subs.push(Sub { conn_id, outbox });
                    }
                }
                let _ = done.send(self.info.clone());
            }
            Cmd::Detach(conn_id) => self.subs.retain(|s| s.conn_id != conn_id),
            Cmd::Input(data) => {
                #[cfg(feature = "testing")]
                if data == TEST_PANIC_INPUT {
                    panic!("test panic requested");
                }
                if self.info.exit.is_none() {
                    self.pty.write(data);
                }
            }
            Cmd::Resize { cols, rows, done } => {
                self.apply_size(cols, rows);
                let _ = done.send(());
            }
            Cmd::Interrupt => {
                if self.info.exit.is_none() {
                    // The terminal turns this byte into SIGINT (Unix) or Ctrl-C (ConPTY).
                    self.pty.write(vec![0x03]);
                }
            }
            Cmd::SetLabels { labels, done } => {
                let _ = done.send(self.set_labels(labels));
            }
            Cmd::Respawn { cwd, argv, done } => {
                let result = self.respawn(cwd, argv).await;
                let _ = done.send(result);
            }
            Cmd::Capture { history, done } => {
                let _ = done.send(self.terminal.text(history));
            }
            Cmd::Terminate(done) => {
                if self.info.exit.is_none() {
                    // Taking the tree makes `poll_exit` a no-op, and `exit` being set stops the
                    // tick and EOF paths, so the exit is finished exactly once, here.
                    // A program that already exited and is only draining keeps its exit code.
                    let code = self.draining.and_then(|(code, _)| code);
                    self.stop_process().await;
                    self.finish_exit(code);
                }
                let _ = done.send(());
            }
            Cmd::Kill(done) => {
                for sub in self.subs.drain(..) {
                    sub.outbox.send_json(event_json(&Event::Detached {
                        name: self.info.name.clone(),
                        reason: DetachReason::Killed,
                    }));
                }
                self.stop_process().await;
                let _ = done.send(());
                return true;
            }
        }
        false
    }

    fn apply_size(&mut self, cols: u16, rows: u16) {
        if (cols, rows) == (self.info.cols, self.info.rows) {
            return;
        }
        self.terminal.resize(cols, rows);
        if let Some(master) = &self.pty.master {
            let _ = master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
        self.info.cols = cols;
        self.info.rows = rows;
        self.publish();
    }

    fn set_labels(&mut self, labels: BTreeMap<String, String>) -> Result<SessionInfo, ErrorBody> {
        let mut merged = self.info.labels.clone();
        for (key, value) in labels {
            if value.is_empty() {
                merged.remove(&key);
            } else {
                merged.insert(key, value);
            }
        }
        validate_labels(&merged).map_err(invalid)?;
        self.info.labels = merged;
        self.publish();
        Ok(self.info.clone())
    }

    fn on_output(&mut self, chunk: &[u8]) {
        let fed = self.terminal.feed(chunk);
        // Answer the program's queries now, with or without a client.
        self.pty.write(fed.replies);
        self.info.last_activity = now_secs();
        self.publish();
        if let Some((_, last)) = &mut self.draining {
            *last = Instant::now();
        }
        if !fed.forward.is_empty() {
            let name = &self.info.name;
            self.subs.retain(|sub| {
                if sub.outbox.is_closed() {
                    return false;
                }
                match sub.outbox.try_send_output(name, &fed.forward) {
                    Ok(()) => true,
                    Err(Overflow) => {
                        tracing::warn!(session = %name, "detaching a client that cannot keep up");
                        sub.outbox.send_json(event_json(&Event::Detached {
                            name: name.clone(),
                            reason: DetachReason::Slow,
                        }));
                        false
                    }
                }
            });
        }
    }

    fn on_eof(&mut self) {
        self.pty.reader_done = true;
        if self.info.exit.is_none() {
            self.poll_exit();
        }
    }

    /// Notices the program's exit, and finishes the exit once its output is drained.
    fn poll_exit(&mut self) {
        match self.draining {
            None => {
                let Some(tree) = self.pty.tree.as_mut() else {
                    return;
                };
                if let Some(code) = tree.try_wait() {
                    if self.pty.reader_done {
                        self.finish_exit(code);
                    } else {
                        self.draining = Some((code, Instant::now()));
                    }
                }
            }
            Some((code, last)) => {
                if self.pty.reader_done || last.elapsed() >= QUIET {
                    self.finish_exit(code);
                }
            }
        }
    }

    fn finish_exit(&mut self, code: Option<i32>) {
        self.draining = None;
        self.info.exit = Some(ExitInfo { code });
        self.publish();
        tracing::info!(name = %self.info.name, ?code, "session exited");
        let event = Event::Exited {
            name: self.info.name.clone(),
            code,
        };
        for sub in &self.subs {
            sub.outbox.send_json(event_json(&event));
        }
        let _ = self.events.send(event);
    }

    /// Ends the program's whole tree. The tree moves to a blocking thread meanwhile.
    async fn stop_process(&mut self) {
        if let Some(mut tree) = self.pty.tree.take() {
            let _ = tokio::task::spawn_blocking(move || tree.kill_tree()).await;
        }
    }

    async fn respawn(
        &mut self,
        cwd: Option<String>,
        argv: Option<Vec<String>>,
    ) -> Result<SessionInfo, ErrorBody> {
        let cwd = cwd.unwrap_or_else(|| self.info.cwd.clone());
        let argv = argv.unwrap_or_else(|| self.info.argv.clone());
        if argv.is_empty() {
            return Err(invalid("argv must not be empty"));
        }
        self.stop_process().await;
        self.terminal.reset_modes();
        let spec = SpawnSpec {
            cwd: PathBuf::from(&cwd),
            argv: argv.clone(),
            env: self.env.clone(),
            cols: self.info.cols,
            rows: self.info.rows,
        };
        match launch(&spec) {
            Ok(pty) => {
                // Dropping the old PTY closes its master, which ends its reader.
                self.pty = pty;
                self.draining = None;
                let now = now_secs();
                self.info.cwd = cwd;
                self.info.argv = argv;
                self.info.pid = self.pty.pid;
                self.info.created = now;
                self.info.last_activity = now;
                self.info.exit = None;
                self.publish();
                // Clients' terminals may still hold modes the old program left on.
                let seed = self.terminal.seed();
                for sub in &self.subs {
                    sub.outbox.send_seed(&self.info.name, &seed);
                }
                Ok(self.info.clone())
            }
            Err(e) => {
                tracing::warn!(name = %self.info.name, "cannot respawn: {e}");
                if self.info.exit.is_none() {
                    self.finish_exit(None);
                }
                Err(spawn_failed(&argv, &e))
            }
        }
    }
}
