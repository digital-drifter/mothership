//! The accept loop and per-connection request handling.

use crate::config::Config;
use crate::listen::{BindError, Conn, bind};
use crate::outbox::Outbox;
use crate::session::{SessionHandle, start_session};
use msd_protocol::{
    CreateParams, ErrorBody, ErrorCode, Event, Frame, FrameDecoder, Op, PROTOCOL_VERSION,
    ReplyBody, Request, Response, SessionInfo, endpoint,
    validate::{validate_labels, validate_size},
};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, split};
use tokio::sync::{Notify, broadcast, mpsc};

/// Every session, running or exited, by name.
#[derive(Default)]
struct Registry {
    sessions: HashMap<String, SessionHandle>,
    /// Names of sessions being started right now. The program is spawned without holding the
    /// registry lock, so the name is held here meanwhile.
    reserved: HashSet<String>,
    /// Set by `shutdown`: nothing new may start.
    stopping: bool,
}

struct Shared {
    cfg: Config,
    registry: Mutex<Registry>,
    shutdown: Notify,
    /// Open client connections.
    connections: AtomicUsize,
    /// Sessions in the registry, kept current through `session_count_changed`.
    sessions: AtomicUsize,
    /// Source of connection ids.
    next_conn: AtomicU64,
    /// Lifecycle events for connections that subscribed.
    events: broadcast::Sender<Event>,
    /// Woken whenever a count above changes, so the idle timer can start or stop.
    activity: Notify,
}

impl Shared {
    fn busy(&self) -> bool {
        self.connections.load(Ordering::SeqCst) + self.sessions.load(Ordering::SeqCst) > 0
    }

    /// Records how many sessions exist now.
    fn session_count_changed(&self, count: usize) {
        self.sessions.store(count, Ordering::SeqCst);
        self.activity.notify_one();
    }
}

/// Counts one open connection for as long as it lives.
struct ConnectionGuard(Arc<Shared>);

impl ConnectionGuard {
    fn new(shared: &Arc<Shared>) -> ConnectionGuard {
        shared.connections.fetch_add(1, Ordering::SeqCst);
        shared.activity.notify_one();
        ConnectionGuard(shared.clone())
    }
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::SeqCst);
        self.0.activity.notify_one();
    }
}

/// Serves until a client asks for shutdown. Returns quietly if another daemon already runs.
pub async fn run(cfg: Config) -> anyhow::Result<()> {
    let endpoint = endpoint(&cfg.instance)?;
    let mut listener = match bind(&endpoint).await {
        Ok(l) => l,
        Err(BindError::AlreadyRunning) => {
            tracing::info!(instance = %cfg.instance, "another daemon is already running");
            return Ok(());
        }
        Err(BindError::Io(e)) => {
            // A spawned daemon has no stderr; the log file is the only place this shows.
            tracing::error!(instance = %cfg.instance, "refusing to start: {e}");
            return Err(e.into());
        }
    };
    tracing::info!(instance = %cfg.instance, ?endpoint, "listening");
    // Only the daemon that owns the instance gets here, so only it writes the pid file.
    let pid_path = write_pid_file(&cfg.instance);
    let shared = Arc::new(Shared {
        cfg,
        registry: Mutex::new(Registry::default()),
        shutdown: Notify::new(),
        connections: AtomicUsize::new(0),
        sessions: AtomicUsize::new(0),
        next_conn: AtomicU64::new(1),
        events: broadcast::channel(1024).0,
        activity: Notify::new(),
    });
    // The idle timer runs only while there are no connections and no sessions.
    let idle = tokio::time::sleep(shared.cfg.idle_exit);
    tokio::pin!(idle);
    let mut idle_armed = true;
    #[cfg(unix)]
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    #[cfg(not(unix))]
    let mut sigterm = ();
    loop {
        tokio::select! {
            biased;
            () = terminated(&mut sigterm) => {
                tracing::info!("SIGTERM received");
                shutdown_sessions(&shared).await;
                break;
            }
            accepted = listener.accept() => match accepted {
                Ok(conn) => {
                    let guard = ConnectionGuard::new(&shared);
                    tokio::spawn(serve(shared.clone(), conn, guard));
                }
                Err(e) => {
                    tracing::warn!("accept failed: {e}");
                    // Out of descriptors (or a broken endpoint) fails at once, again and
                    // again: back off instead of spinning.
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            },
            () = shared.shutdown.notified() => break,
            () = &mut idle, if idle_armed => {
                if shared.busy() {
                    idle_armed = false;
                } else {
                    tracing::info!("idle, exiting");
                    break;
                }
            }
            () = shared.activity.notified() => {
                if shared.busy() {
                    idle_armed = false;
                } else if !idle_armed {
                    idle.as_mut().reset(tokio::time::Instant::now() + shared.cfg.idle_exit);
                    idle_armed = true;
                }
            }
        }
    }
    tracing::info!("shutting down");
    if let Some(path) = pid_path {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

#[cfg(unix)]
async fn terminated(signal: &mut tokio::signal::unix::Signal) {
    signal.recv().await;
}

/// Windows has no SIGTERM; sessions die with their job object when the daemon is ended.
#[cfg(not(unix))]
async fn terminated(_: &mut ()) {
    std::future::pending::<()>().await
}

/// Records this process's id for the desktop app. A failure is logged, not fatal.
fn write_pid_file(instance: &str) -> Option<std::path::PathBuf> {
    let path = msd_protocol::endpoint::pid_file(instance).ok()?;
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, format!("{}\n", std::process::id())));
    match written {
        Ok(()) => Some(path),
        Err(e) => {
            tracing::warn!("could not write {}: {e}", path.display());
            None
        }
    }
}

fn reply(outbox: &Outbox, response: &Response) -> bool {
    match serde_json::to_vec(response) {
        Ok(json) => outbox.send_json(json),
        Err(_) => false,
    }
}

fn ok(outbox: &Outbox, id: u64, body: ReplyBody) {
    reply(outbox, &Response::ok(id, body));
}

fn fail(outbox: &Outbox, id: u64, error: ErrorBody) {
    reply(outbox, &Response::err(id, error.code, error.message));
}

fn session_body(session: SessionInfo) -> ReplyBody {
    ReplyBody {
        session: Some(session),
        ..Default::default()
    }
}

async fn serve(shared: Arc<Shared>, conn: Conn, _guard: ConnectionGuard) {
    let (mut reader, writer) = split(conn);
    let (outbox, receiver) = Outbox::new(shared.cfg.outbox_limit);
    let writer_task = tokio::spawn(async move {
        if let Err(e) = receiver.run(writer).await {
            tracing::debug!("connection write failed: {e}");
        }
    });

    let conn_id = shared.next_conn.fetch_add(1, Ordering::Relaxed);
    let mut subscription = None;
    let stop_daemon =
        connection_loop(&shared, &mut reader, &outbox, conn_id, &mut subscription).await;

    // The connection is going away: stop its event feed and leave every session.
    if let Some(task) = subscription {
        task.abort();
    }
    let handles: Vec<SessionHandle> = lock(&shared.registry).sessions.values().cloned().collect();
    for handle in handles {
        handle.detach(conn_id).await;
    }
    // Dropping the last sender lets the writer flush what is queued, then finish.
    drop(outbox);
    let _ = writer_task.await;
    if stop_daemon {
        shared.shutdown.notify_one();
    }
}

fn find(shared: &Shared, name: &str) -> Result<SessionHandle, ErrorBody> {
    lock(&shared.registry)
        .sessions
        .get(name)
        .cloned()
        .ok_or_else(|| ErrorBody {
            code: ErrorCode::NotFound,
            message: format!("no session named {name}"),
        })
}

fn invalid(message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: ErrorCode::Invalid,
        message: message.into(),
    }
}

fn broadcast_event(shared: &Shared, event: Event) {
    // No subscribers is fine.
    let _ = shared.events.send(event);
}

/// Forwards lifecycle events to one connection until the task is aborted.
fn subscribe(shared: &Shared, outbox: Outbox) -> tokio::task::JoinHandle<()> {
    let mut events = shared.events.subscribe();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    let Ok(json) = serde_json::to_vec(&event) else {
                        continue;
                    };
                    if !outbox.send_json(json) {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    })
}

/// Why a JSON frame isn't a request.
enum BadRequest {
    /// Not JSON at all: the stream can't be trusted any more.
    Corrupt(String),
    /// JSON the daemon can't act on. The connection is fine; the request gets an error reply.
    Invalid { id: u64, message: String },
}

fn parse_request(json: &[u8]) -> Result<Request, BadRequest> {
    let value: serde_json::Value =
        serde_json::from_slice(json).map_err(|e| BadRequest::Corrupt(e.to_string()))?;
    let id = value.get("id").and_then(serde_json::Value::as_u64);
    let op = value
        .get("op")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    serde_json::from_value::<Request>(value).map_err(|e| {
        let message = match op {
            Some(op) if !Op::NAMES.contains(&op.as_str()) => format!("unknown op {op}"),
            _ => e.to_string(),
        };
        BadRequest::Invalid {
            id: id.unwrap_or(0),
            message,
        }
    })
}

/// Runs `work` on its own task and replies to request `id` when it finishes, so the
/// connection keeps reading (and routing input to other sessions) meanwhile.
fn background(
    outbox: &Outbox,
    id: u64,
    work: impl Future<Output = Result<ReplyBody, ErrorBody>> + Send + 'static,
) {
    let outbox = outbox.clone();
    tokio::spawn(async move {
        match work.await {
            Ok(body) => ok(&outbox, id, body),
            Err(error) => fail(&outbox, id, error),
        }
    });
}

/// Reads frames until the client goes away or must be dropped. True if the daemon should stop.
async fn connection_loop(
    shared: &Arc<Shared>,
    reader: &mut tokio::io::ReadHalf<Conn>,
    outbox: &Outbox,
    conn_id: u64,
    subscription: &mut Option<tokio::task::JoinHandle<()>>,
) -> bool {
    let mut decoder = FrameDecoder::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut said_hello = false;
    // A shutdown running in the background says so here once its reply is queued.
    let (stop_tx, mut stop_rx) = mpsc::unbounded_channel::<()>();
    loop {
        let n = tokio::select! {
            read = reader.read(&mut buf) => match read {
                Ok(0) | Err(_) => return false,
                Ok(n) => n,
            },
            Some(()) = stop_rx.recv() => return true,
        };
        decoder.push(&buf[..n]);
        loop {
            let frame = match decoder.next_frame() {
                Ok(Some(f)) => f,
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!("dropping connection: {e}");
                    return false;
                }
            };
            let json = match frame {
                Frame::Json(json) => json,
                Frame::Input { session, data } if said_hello => {
                    // Unknown names are ignored, like keys sent to a session that just went away.
                    if let Ok(handle) = find(shared, &session) {
                        handle.input(data);
                    }
                    continue;
                }
                _ => {
                    tracing::warn!("dropping connection: a frame that doesn't belong here");
                    return false;
                }
            };
            let request = match parse_request(&json) {
                Ok(request) => request,
                Err(BadRequest::Corrupt(e)) => {
                    tracing::warn!("dropping connection: a frame that isn't JSON: {e}");
                    return false;
                }
                Err(BadRequest::Invalid { id, message }) => {
                    tracing::warn!(id, "invalid request: {message}");
                    fail(outbox, id, invalid(message));
                    continue;
                }
            };
            let id = request.id;
            match request.op {
                Op::Hello { protocol, client } => {
                    if protocol != PROTOCOL_VERSION {
                        tracing::warn!(protocol, "dropping connection: protocol version mismatch");
                        reply(
                            outbox,
                            &Response {
                                id,
                                ok: false,
                                body: ReplyBody {
                                    protocol: Some(PROTOCOL_VERSION),
                                    ..Default::default()
                                },
                                error: Some(ErrorBody {
                                    code: ErrorCode::VersionMismatch,
                                    message: format!(
                                        "client speaks protocol {protocol}, daemon speaks {PROTOCOL_VERSION}"
                                    ),
                                }),
                            },
                        );
                        return false;
                    }
                    tracing::debug!(%client, "hello");
                    said_hello = true;
                    ok(
                        outbox,
                        id,
                        ReplyBody {
                            protocol: Some(PROTOCOL_VERSION),
                            daemon_version: Some(crate::VERSION.to_owned()),
                            pid: Some(std::process::id()),
                            ..Default::default()
                        },
                    );
                }
                _ if !said_hello => {
                    tracing::warn!("dropping connection: a request before hello");
                    reply(
                        outbox,
                        &Response::err(id, ErrorCode::Invalid, "hello must come first"),
                    );
                    return false;
                }
                Op::Shutdown => {
                    let shared = shared.clone();
                    let outbox = outbox.clone();
                    let stop = stop_tx.clone();
                    tokio::spawn(async move {
                        shutdown_sessions(&shared).await;
                        ok(&outbox, id, ReplyBody::default());
                        // The connection stops the daemon once its reply is written. If the
                        // connection is already gone, stop it here.
                        if stop.send(()).is_err() {
                            shared.shutdown.notify_one();
                        }
                    });
                }
                Op::Subscribe => {
                    if subscription.is_none() {
                        *subscription = Some(subscribe(shared, outbox.clone()));
                    }
                    ok(outbox, id, ReplyBody::default());
                }
                Op::Create(params) => {
                    let shared = shared.clone();
                    background(outbox, id, async move {
                        create_session(&shared, params).await.map(session_body)
                    });
                }
                Op::Respawn { name, cwd, argv } => match find(shared, &name) {
                    Ok(handle) => {
                        let shared = shared.clone();
                        background(outbox, id, async move {
                            let session = handle.respawn(cwd, argv).await?;
                            tracing::info!(%name, pid = session.pid, "session respawned");
                            broadcast_event(
                                &shared,
                                Event::SessionChanged {
                                    session: session.clone(),
                                },
                            );
                            Ok(session_body(session))
                        });
                    }
                    Err(error) => fail(outbox, id, error),
                },
                Op::Kill { name } => match remove(shared, &name) {
                    Ok(handle) => {
                        let shared = shared.clone();
                        background(outbox, id, async move {
                            let session = handle.info();
                            handle.kill().await;
                            tracing::info!(%name, "session killed");
                            broadcast_event(&shared, Event::SessionRemoved { session });
                            Ok(ReplyBody::default())
                        });
                    }
                    Err(error) => fail(outbox, id, error),
                },
                op => {
                    if let Err(error) = dispatch(shared, outbox, conn_id, id, op).await {
                        fail(outbox, id, error);
                    }
                }
            }
        }
    }
}

/// Takes a session out of the registry.
fn remove(shared: &Shared, name: &str) -> Result<SessionHandle, ErrorBody> {
    let mut registry = lock(&shared.registry);
    let handle = registry.sessions.remove(name).ok_or_else(|| ErrorBody {
        code: ErrorCode::NotFound,
        message: format!("no session named {name}"),
    })?;
    shared.session_count_changed(registry.sessions.len());
    Ok(handle)
}

/// Starts a session. The name is reserved under the registry lock, but the program is spawned
/// after it is released (on a blocking thread), so other sessions never wait on a spawn.
async fn create_session(shared: &Shared, params: CreateParams) -> Result<SessionInfo, ErrorBody> {
    {
        let mut registry = lock(&shared.registry);
        if registry.stopping {
            return Err(ErrorBody {
                code: ErrorCode::Internal,
                message: "the daemon is shutting down".into(),
            });
        }
        if registry.sessions.contains_key(&params.name) || registry.reserved.contains(&params.name)
        {
            return Err(ErrorBody {
                code: ErrorCode::Duplicate,
                message: format!("a session named {} already exists", params.name),
            });
        }
        registry.reserved.insert(params.name.clone());
    }
    let name = params.name.clone();
    let argv0 = params.argv.first().cloned().unwrap_or_default();
    let cfg = shared.cfg.clone();
    let events = shared.events.clone();
    let spawned = tokio::task::spawn_blocking(move || start_session(params, &cfg, events)).await;
    let result = spawned.unwrap_or_else(|e| {
        Err(ErrorBody {
            code: ErrorCode::Internal,
            message: format!("starting the session failed: {e}"),
        })
    });

    let handle = match result {
        Ok(handle) => handle,
        Err(error) => {
            lock(&shared.registry).reserved.remove(&name);
            tracing::warn!(%name, argv0, code = ?error.code, "cannot start session: {}", error.message);
            return Err(error);
        }
    };
    let stopping = {
        let mut registry = lock(&shared.registry);
        registry.reserved.remove(&name);
        if !registry.stopping {
            registry.sessions.insert(name.clone(), handle.clone());
            shared.session_count_changed(registry.sessions.len());
        }
        registry.stopping
    };
    if stopping {
        // `shutdown` ran while this session was starting; it can't see it, so end it here.
        handle.kill().await;
        return Err(ErrorBody {
            code: ErrorCode::Internal,
            message: "the daemon is shutting down".into(),
        });
    }
    let session = handle.info();
    tracing::info!(%name, argv0, pid = session.pid, "session created");
    broadcast_event(
        shared,
        Event::SessionCreated {
            session: session.clone(),
        },
    );
    Ok(session)
}

/// Stops accepting new sessions and kills every existing one at once.
async fn shutdown_sessions(shared: &Shared) {
    let handles: Vec<SessionHandle> = {
        let mut registry = lock(&shared.registry);
        registry.stopping = true;
        registry.sessions.drain().map(|(_, h)| h).collect()
    };
    shared.session_count_changed(0);
    tracing::info!(sessions = handles.len(), "shutdown requested");
    let kills: Vec<_> = handles
        .into_iter()
        .map(|h| tokio::spawn(async move { h.kill().await }))
        .collect();
    for kill in kills {
        let _ = kill.await;
    }
}

/// The quick session operations, handled in line. An `Err` becomes the error reply; success
/// replies are sent here (an attach's reply is sent by the session itself, so it precedes the
/// seed).
async fn dispatch(
    shared: &Shared,
    outbox: &Outbox,
    conn_id: u64,
    id: u64,
    op: Op,
) -> Result<(), ErrorBody> {
    match op {
        Op::List => {
            let mut sessions: Vec<SessionInfo> = lock(&shared.registry)
                .sessions
                .values()
                .map(SessionHandle::info)
                .collect();
            sessions.sort_by(|a, b| a.created.cmp(&b.created).then(a.name.cmp(&b.name)));
            ok(
                outbox,
                id,
                ReplyBody {
                    sessions: Some(sessions),
                    ..Default::default()
                },
            );
        }
        Op::SetLabels { name, labels } => {
            validate_labels(&labels).map_err(invalid)?;
            let session = find(shared, &name)?.set_labels(labels).await?;
            broadcast_event(
                shared,
                Event::SessionChanged {
                    session: session.clone(),
                },
            );
            ok(outbox, id, session_body(session));
        }
        Op::Terminate { name } => {
            let handle = find(shared, &name)?;
            background(outbox, id, async move {
                handle.terminate().await;
                Ok(ReplyBody::default())
            });
        }
        Op::Interrupt { name } => {
            find(shared, &name)?.interrupt().await;
            ok(outbox, id, ReplyBody::default());
        }
        Op::Resize { name, cols, rows } => {
            validate_size(cols, rows).map_err(invalid)?;
            let handle = find(shared, &name)?;
            handle.resize(cols, rows).await?;
            broadcast_event(
                shared,
                Event::SessionChanged {
                    session: handle.info(),
                },
            );
            ok(outbox, id, ReplyBody::default());
        }
        Op::Attach { name, cols, rows } => {
            let size = match (cols, rows) {
                (Some(c), Some(r)) => {
                    validate_size(c, r).map_err(invalid)?;
                    Some((c, r))
                }
                (None, None) => None,
                _ => return Err(invalid("cols and rows go together")),
            };
            let handle = find(shared, &name)?;
            let before = handle.info();
            let after = handle.attach(id, conn_id, outbox.clone(), size).await?;
            if (before.cols, before.rows) != (after.cols, after.rows) {
                broadcast_event(shared, Event::SessionChanged { session: after });
            }
        }
        Op::Detach { name } => {
            find(shared, &name)?.detach(conn_id).await;
            ok(outbox, id, ReplyBody::default());
        }
        Op::Capture { name, history } => {
            let text = find(shared, &name)?.capture(history).await?;
            ok(
                outbox,
                id,
                ReplyBody {
                    text: Some(text),
                    ..Default::default()
                },
            );
        }
        // Handled by the caller.
        Op::Hello { .. }
        | Op::Subscribe
        | Op::Shutdown
        | Op::Create(_)
        | Op::Respawn { .. }
        | Op::Kill { .. } => {}
    }
    Ok(())
}

fn lock(registry: &Mutex<Registry>) -> std::sync::MutexGuard<'_, Registry> {
    registry.lock().unwrap_or_else(|e| e.into_inner())
}
