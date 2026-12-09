mod common;

use common::{RawConn, TestDaemon, create, pid_alive, raw_connect, testbin};
use msctl::client::{Client, ClientError, Incoming, IncomingItem};
use msd_protocol::{
    CreateParams, DetachReason, ErrorCode, Event, Frame, FrameDecoder, Op, PROTOCOL_VERSION,
    Request, ServerMessage, SessionInfo, encode,
};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const SHORT: Duration = Duration::from_secs(3);

async fn next(incoming: &mut Incoming, within: Duration) -> Option<IncomingItem> {
    tokio::time::timeout(within, incoming.next())
        .await
        .ok()
        .flatten()
}

/// Reads output for `needle` until `within` passes. Returns everything read.
async fn read_until(client: &mut Incoming, needle: &str, within: Duration) -> (bool, Vec<u8>) {
    let deadline = Instant::now() + within;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        let left = deadline - Instant::now();
        if let Some(IncomingItem::Output { data, .. }) = next(client, left).await {
            seen.extend_from_slice(&data);
            if String::from_utf8_lossy(&seen).contains(needle) {
                return (true, seen);
            }
        }
    }
    (false, seen)
}

/// Waits for the `Exited` event of `name`, returning its code.
async fn wait_exited(client: &mut Incoming, name: &str, within: Duration) -> Option<Option<i32>> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        let left = deadline - Instant::now();
        if let Some(IncomingItem::Event(Event::Exited { name: n, code })) = next(client, left).await
            && n == name
        {
            return Some(code);
        }
    }
    None
}

/// A subscribed connection: keep the client alive while reading the incoming side.
async fn subscribed(daemon: &TestDaemon) -> (Client, Incoming) {
    let (client, incoming) = daemon.connect().await;
    client.subscribe().await.unwrap();
    (client, incoming)
}

async fn list(client: &Client) -> Vec<SessionInfo> {
    client.request(Op::List).await.unwrap().sessions.unwrap()
}

async fn capture(client: &Client, name: &str, history: bool) -> String {
    client
        .request(Op::Capture {
            name: name.into(),
            history,
        })
        .await
        .unwrap()
        .text
        .unwrap()
}

async fn wait_capture(client: &Client, name: &str, needle: &str, within: Duration) -> String {
    let deadline = Instant::now() + within;
    loop {
        let text = capture(client, name, false).await;
        if text.contains(needle) || Instant::now() >= deadline {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn attach(name: &str) -> Op {
    Op::Attach {
        name: name.into(),
        cols: None,
        rows: None,
    }
}

fn daemon_error(result: Result<msd_protocol::ReplyBody, ClientError>) -> msd_protocol::ErrorBody {
    match result {
        Err(ClientError::Daemon(e)) => e,
        other => panic!("expected a daemon error, got {other:?}"),
    }
}

async fn wait_gone(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if !pid_alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    !pid_alive(pid)
}

/// A connection with no client task on top, so nothing drains it.
struct Raw {
    conn: Box<dyn RawConn>,
    decoder: FrameDecoder,
    next_id: u64,
}

impl Raw {
    async fn open(daemon: &TestDaemon) -> Raw {
        let mut raw = Raw {
            conn: raw_connect(&daemon.instance).await,
            decoder: FrameDecoder::new(),
            next_id: 1,
        };
        raw.send(Op::Hello {
            protocol: PROTOCOL_VERSION,
            client: "raw".into(),
        })
        .await;
        match raw.frame(SHORT).await {
            Some(Frame::Json(_)) => {}
            other => panic!("expected the hello reply, got {other:?}"),
        }
        raw
    }

    async fn send(&mut self, op: Op) {
        let id = self.next_id;
        self.next_id += 1;
        let json = serde_json::to_vec(&Request { id, op }).unwrap();
        let mut bytes = Vec::new();
        encode(&Frame::Json(json), &mut bytes).unwrap();
        self.conn.write_all(&bytes).await.unwrap();
    }

    async fn frame(&mut self, within: Duration) -> Option<Frame> {
        let deadline = Instant::now() + within;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            if let Some(frame) = self.decoder.next_frame().unwrap() {
                return Some(frame);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            match tokio::time::timeout(left, self.conn.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => self.decoder.push(&buf[..n]),
                _ => return None,
            }
        }
    }
}

#[tokio::test]
async fn create_and_list() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    let labels = BTreeMap::from([("project".to_string(), "p".to_string())]);
    let reply = client
        .request(Op::Create(CreateParams {
            name: "a".into(),
            cwd: std::env::temp_dir().display().to_string(),
            argv: testbin(&["sleep", "600"]),
            env: Default::default(),
            cols: 80,
            rows: 24,
            labels: labels.clone(),
        }))
        .await
        .unwrap();
    assert_eq!(reply.session.unwrap().name, "a");
    let sessions = list(&client).await;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].labels, labels);
    assert_eq!(sessions[0].exit, None);
    assert!(sessions[0].pid > 0);
    assert_eq!((sessions[0].cols, sessions[0].rows), (80, 24));
}

#[tokio::test]
async fn duplicate_name_rejected() {
    let daemon = TestDaemon::start();
    let (_sub_client, mut sub) = subscribed(&daemon).await;
    let client = daemon.client().await;
    client
        .request(create("a", testbin(&["sleep", "600"])))
        .await
        .unwrap();
    let err = daemon_error(
        client
            .request(create("a", testbin(&["sleep", "600"])))
            .await,
    );
    assert_eq!(err.code, ErrorCode::Duplicate);

    client
        .request(create("b", testbin(&["exit", "0"])))
        .await
        .unwrap();
    assert!(wait_exited(&mut sub, "b", SHORT).await.is_some());
    let err = daemon_error(client.request(create("b", testbin(&["exit", "0"]))).await);
    assert_eq!(err.code, ErrorCode::Duplicate);
}

#[tokio::test]
async fn invalid_create_rejected() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    let ok_argv = testbin(&["sleep", "1"]);

    let err = daemon_error(client.request(create("bad name", ok_argv.clone())).await);
    assert_eq!(err.code, ErrorCode::Invalid);

    let Op::Create(mut params) = create("zero", ok_argv.clone()) else {
        unreachable!()
    };
    params.cols = 0;
    let err = daemon_error(client.request(Op::Create(params)).await);
    assert_eq!(err.code, ErrorCode::Invalid);

    let err = daemon_error(client.request(create("empty", vec![])).await);
    assert_eq!(err.code, ErrorCode::Invalid);

    let err = daemon_error(
        client
            .request(create(
                "missing",
                vec!["definitely-not-a-program-msd".into()],
            ))
            .await,
    );
    assert_eq!(err.code, ErrorCode::SpawnFailed);
    assert!(err.message.contains("PATH"), "message: {}", err.message);
    assert!(list(&client).await.is_empty());
}

#[tokio::test]
async fn exited_session_keeps_code_and_screen() {
    let daemon = TestDaemon::start();
    let (_sub_client, mut sub) = subscribed(&daemon).await;
    let client = daemon.client().await;
    client
        .request(create("a", testbin(&["echo", "bye"])))
        .await
        .unwrap();
    assert_eq!(wait_exited(&mut sub, "a", SHORT).await, Some(Some(0)));
    let sessions = list(&client).await;
    assert_eq!(sessions[0].exit.as_ref().unwrap().code, Some(0));
    assert!(capture(&client, "a", false).await.contains("bye"));

    client
        .request(create("b", testbin(&["exit", "7"])))
        .await
        .unwrap();
    assert_eq!(wait_exited(&mut sub, "b", SHORT).await, Some(Some(7)));
    let sessions = list(&client).await;
    let b = sessions.iter().find(|s| s.name == "b").unwrap();
    assert_eq!(b.exit.as_ref().unwrap().code, Some(7));
}

#[tokio::test]
async fn attach_exited_gets_seed_then_exited_event() {
    let daemon = TestDaemon::start();
    let (_sub_client, mut sub) = subscribed(&daemon).await;
    let client = daemon.client().await;
    client
        .request(create("a", testbin(&["echo", "bye"])))
        .await
        .unwrap();
    assert!(wait_exited(&mut sub, "a", SHORT).await.is_some());

    let mut raw = Raw::open(&daemon).await;
    raw.send(attach("a")).await;
    let Some(Frame::Json(first)) = raw.frame(SHORT).await else {
        panic!("the reply must come first")
    };
    let ServerMessage::Response(reply) = ServerMessage::parse(&first).unwrap() else {
        panic!("the first frame must be the reply")
    };
    assert!(reply.ok);
    let mut output = Vec::new();
    loop {
        match raw.frame(SHORT).await.expect("output then the event") {
            Frame::Output { data, .. } => output.extend_from_slice(&data),
            Frame::Json(json) => {
                assert_eq!(
                    ServerMessage::parse(&json).unwrap(),
                    ServerMessage::Event(Event::Exited {
                        name: "a".into(),
                        code: Some(0)
                    })
                );
                break;
            }
            Frame::Input { .. } => panic!("unexpected input frame"),
        }
    }
    assert!(String::from_utf8_lossy(&output).contains("bye"));
}

#[tokio::test]
async fn input_reaches_program() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = daemon.connect().await;
    client
        .request(create("a", testbin(&["cat"])))
        .await
        .unwrap();
    client.request(attach("a")).await.unwrap();
    client.input("a", b"ping\r").unwrap();
    let (found, seen) = read_until(&mut incoming, "ping", SHORT).await;
    assert!(found, "no echo, saw {:?}", String::from_utf8_lossy(&seen));
}

#[tokio::test]
async fn interrupt_stops_program() {
    let daemon = TestDaemon::start();
    let (_sub_client, mut sub) = subscribed(&daemon).await;
    let client = daemon.client().await;
    client
        .request(create("a", testbin(&["sleep", "600"])))
        .await
        .unwrap();
    // The first interrupt can land before the program is ready for it, so repeat until it works.
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut exited = false;
    while !exited && Instant::now() < deadline {
        client
            .request(Op::Interrupt { name: "a".into() })
            .await
            .unwrap();
        exited = wait_exited(&mut sub, "a", Duration::from_millis(500))
            .await
            .is_some();
    }
    assert!(exited, "the program did not stop on interrupt");
}

#[tokio::test]
async fn daemon_answers_queries_without_client() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    client
        .request(create("q", testbin(&["query"])))
        .await
        .unwrap();
    let text = wait_capture(&client, "q", "got:", SHORT).await;
    assert!(text.contains("got:"), "screen: {text:?}");
    assert!(!text.contains("timeout"), "screen: {text:?}");
}

#[tokio::test]
async fn queries_not_forwarded_to_clients() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = daemon.connect().await;
    client
        .request(create("q", testbin(&["cat"])))
        .await
        .unwrap();
    // Attached clients survive a respawn, so this one is attached before the query is sent.
    client.request(attach("q")).await.unwrap();
    client
        .request(Op::Respawn {
            name: "q".into(),
            cwd: None,
            argv: Some(testbin(&["query"])),
        })
        .await
        .unwrap();
    let (found, seen) = read_until(&mut incoming, "got:", Duration::from_secs(5)).await;
    let text = String::from_utf8_lossy(&seen).into_owned();
    assert!(found, "the program got no reply, saw {text:?}");
    assert!(!text.contains("\x1b[6n"), "query leaked: {text:?}");
}

/// Kills a session that is flooding output while nobody reads it, and checks the daemon
/// neither hangs nor lets the call run past `within`.
#[tokio::test]
async fn kill_of_a_flooding_session_returns() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    client
        .request(create("f", testbin(&["burst", "50"])))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(10),
        client.request(Op::Kill { name: "f".into() }),
    )
    .await
    .expect("kill hung")
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(list(&client).await.is_empty());
}

#[tokio::test]
async fn respawn_of_a_flooding_session_returns() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    client
        .request(create("f", testbin(&["burst", "50"])))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let reply = tokio::time::timeout(
        Duration::from_secs(10),
        client.request(Op::Respawn {
            name: "f".into(),
            cwd: None,
            argv: Some(testbin(&["sleep", "600"])),
        }),
    )
    .await
    .expect("respawn hung")
    .unwrap();
    assert_eq!(reply.session.unwrap().exit, None);
    tokio::time::timeout(
        Duration::from_secs(10),
        client.request(Op::Kill { name: "f".into() }),
    )
    .await
    .expect("kill hung")
    .unwrap();
    assert!(list(&client).await.is_empty());
}

/// Small deterministic generator for attach times.
fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn seed_and_stream_have_no_gap_or_duplicate() {
    let daemon = TestDaemon::start();
    let setup = daemon.client().await;
    let Op::Create(mut params) = create("c", testbin(&["counter", "3000", "1"])) else {
        unreachable!()
    };
    params.cols = 80;
    params.rows = 50;
    setup.request(Op::Create(params)).await.unwrap();

    let instance = daemon.instance.clone();
    let mut tasks = Vec::new();
    for i in 0..100u64 {
        let instance = instance.clone();
        tasks.push(tokio::spawn(async move {
            let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ (i + 1).wrapping_mul(0x1000_0000_01B3);
            let delay = xorshift(&mut state) % 2500;
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let (client, mut incoming) = Client::connect(&instance, Default::default())
                .await
                .unwrap();
            let mut terminal = msd::terminal::Terminal::new(80, 50, 10_000);
            client.request(attach("c")).await.unwrap();
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                match next(&mut incoming, left).await {
                    Some(IncomingItem::Output { data, .. }) => {
                        terminal.feed(&data);
                    }
                    Some(IncomingItem::Event(Event::Exited { .. })) => break,
                    Some(_) => {}
                    None => panic!("client {i}: the run never ended"),
                }
            }
            client
                .request(Op::Detach { name: "c".into() })
                .await
                .unwrap();
            let numbers: Vec<u64> = terminal
                .text(true)
                .lines()
                .filter(|l| !l.is_empty())
                .map(|l| {
                    l.trim()
                        .parse()
                        .unwrap_or_else(|_| panic!("client {i}: line {l:?}"))
                })
                .collect();
            // The seed paints the screen only, so the run starts wherever the screen began.
            assert!(!numbers.is_empty(), "client {i}: nothing on screen");
            assert_eq!(
                numbers.last(),
                Some(&3000),
                "client {i} attached at {delay} ms"
            );
            for pair in numbers.windows(2) {
                assert_eq!(
                    pair[1],
                    pair[0] + 1,
                    "client {i} attached at {delay} ms: gap or duplicate"
                );
            }
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
}

#[tokio::test]
async fn two_clients_both_receive_and_latest_resize_wins() {
    let daemon = TestDaemon::start();
    let (a, mut a_in) = daemon.connect().await;
    let (b, mut b_in) = daemon.connect().await;
    a.request(create("s", testbin(&["cat"]))).await.unwrap();
    a.request(attach("s")).await.unwrap();
    b.request(attach("s")).await.unwrap();
    a.input("s", b"ping\r").unwrap();
    assert!(read_until(&mut a_in, "ping", SHORT).await.0);
    assert!(read_until(&mut b_in, "ping", SHORT).await.0);

    a.request(Op::Resize {
        name: "s".into(),
        cols: 100,
        rows: 30,
    })
    .await
    .unwrap();
    b.request(Op::Resize {
        name: "s".into(),
        cols: 90,
        rows: 20,
    })
    .await
    .unwrap();
    let sessions = list(&a).await;
    assert_eq!((sessions[0].cols, sessions[0].rows), (90, 20));
}

#[tokio::test]
async fn slow_client_is_detached() {
    let daemon = TestDaemon::start();
    let (_sub_client, mut sub) = subscribed(&daemon).await;
    let client = daemon.client().await;
    let mut raw = Raw::open(&daemon).await;
    client
        .request(create("b", testbin(&["burst", "50"])))
        .await
        .unwrap();
    raw.send(attach("b")).await;
    // `raw` now stops reading, so its queue fills.
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(60) {
        let before = Instant::now();
        let sessions = list(&client).await;
        assert!(before.elapsed() < Duration::from_secs(1), "list was slow");
        if sessions[0].exit.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        wait_exited(&mut sub, "b", Duration::from_secs(60)).await,
        Some(Some(0))
    );

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut detached = false;
    while !detached && Instant::now() < deadline {
        match raw.frame(Duration::from_secs(10)).await {
            Some(Frame::Json(json)) => {
                detached = ServerMessage::parse(&json).unwrap()
                    == ServerMessage::Event(Event::Detached {
                        name: "b".into(),
                        reason: DetachReason::Slow,
                    });
            }
            Some(_) => {}
            None => break,
        }
    }
    assert!(detached, "the slow client never got detached{{slow}}");
}

#[tokio::test]
async fn burst_without_clients_stays_responsive() {
    let daemon = TestDaemon::start();
    let (_sub_client, mut sub) = subscribed(&daemon).await;
    let client = daemon.client().await;
    client
        .request(create("b", testbin(&["burst", "50"])))
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let before = Instant::now();
        let sessions = list(&client).await;
        assert!(before.elapsed() < Duration::from_secs(1), "list was slow");
        if sessions[0].exit.is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "the burst never ended");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(wait_exited(&mut sub, "b", SHORT).await.is_some());
    let text = capture(&client, "b", true).await;
    assert!(
        text.lines().count() <= 10_000 + 24,
        "{} lines",
        text.lines().count()
    );
}

#[tokio::test]
async fn abrupt_client_exit_leaves_session_running() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = daemon.connect().await;
    client
        .request(create("s", testbin(&["cat"])))
        .await
        .unwrap();
    let mut raw = Raw::open(&daemon).await;
    raw.send(attach("s")).await;
    assert!(matches!(raw.frame(SHORT).await, Some(Frame::Json(_))));
    drop(raw);

    client.request(attach("s")).await.unwrap();
    client.input("s", b"still\r").unwrap();
    let (found, _) = read_until(&mut incoming, "still", SHORT).await;
    assert!(
        found,
        "the session stopped answering after a client vanished"
    );
    assert_eq!(list(&client).await.len(), 1);
}

#[tokio::test]
async fn respawn_keeps_history_and_resets_modes() {
    let daemon = TestDaemon::start();
    let (_sub_client, mut sub) = subscribed(&daemon).await;
    let client = daemon.client().await;
    client
        .request(create("r", testbin(&["echo", "first"])))
        .await
        .unwrap();
    assert!(wait_exited(&mut sub, "r", SHORT).await.is_some());
    let before = list(&client).await.remove(0);
    // `created` counts whole seconds.
    tokio::time::sleep(Duration::from_millis(1100)).await;

    let reply = client
        .request(Op::Respawn {
            name: "r".into(),
            cwd: None,
            argv: Some(testbin(&["echo", "second"])),
        })
        .await
        .unwrap();
    let info = reply.session.unwrap();
    assert_eq!(info.exit, None);
    assert!(info.created > before.created, "created did not change");
    assert!(wait_exited(&mut sub, "r", SHORT).await.is_some());
    let text = capture(&client, "r", true).await;
    let first = text.find("first").expect("first");
    let second = text.find("second").expect("second");
    assert!(first < second, "screen: {text:?}");
}

#[tokio::test]
async fn kill_removes_and_kills_tree() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = daemon.connect().await;
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("grandchild.pid");
    client
        .request(create(
            "g",
            testbin(&["grandchild", &pidfile.display().to_string()]),
        ))
        .await
        .unwrap();
    client.request(attach("g")).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let grandchild: u32 = loop {
        if let Some(pid) = std::fs::read_to_string(&pidfile)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "no pid file");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let child = list(&client).await[0].pid;
    assert!(pid_alive(grandchild));

    client.request(Op::Kill { name: "g".into() }).await.unwrap();
    assert!(list(&client).await.is_empty());
    assert!(
        wait_gone(child, Duration::from_secs(5)).await,
        "child alive"
    );
    assert!(
        wait_gone(grandchild, Duration::from_secs(5)).await,
        "grandchild alive"
    );
    let deadline = Instant::now() + SHORT;
    let mut detached = false;
    while !detached && Instant::now() < deadline {
        if let Some(IncomingItem::Event(Event::Detached { name, reason })) =
            next(&mut incoming, SHORT).await
        {
            detached = name == "g" && reason == DetachReason::Killed;
        }
    }
    assert!(detached, "no detached{{killed}} event");
}

async fn wait_pidfile(path: &std::path::Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(pid) = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "no pid file");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn terminate_keeps_screen_and_marks_exited() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = daemon.connect().await;
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("grandchild.pid");
    client
        .request(create(
            "t",
            testbin(&["grandchild", &pidfile.display().to_string(), "MARK"]),
        ))
        .await
        .unwrap();
    client.request(attach("t")).await.unwrap();
    let grandchild = wait_pidfile(&pidfile).await;
    let child = list(&client).await[0].pid;
    assert!(
        wait_capture(&client, "t", "MARK", SHORT)
            .await
            .contains("MARK")
    );

    client
        .request(Op::Terminate { name: "t".into() })
        .await
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut exited = false;
    while !exited && Instant::now() < deadline {
        match next(&mut incoming, SHORT).await {
            Some(IncomingItem::Event(Event::Exited { name, .. })) => exited = name == "t",
            Some(IncomingItem::Event(Event::Detached { reason, .. })) => {
                assert_ne!(reason, DetachReason::Killed, "terminate must not detach");
            }
            _ => {}
        }
    }
    assert!(exited, "no exited event");
    let sessions = list(&client).await;
    assert_eq!(sessions.len(), 1);
    assert!(sessions[0].exit.is_some());
    assert!(capture(&client, "t", false).await.contains("MARK"));
    assert!(
        wait_gone(child, Duration::from_secs(5)).await,
        "child alive"
    );
    assert!(
        wait_gone(grandchild, Duration::from_secs(5)).await,
        "grandchild alive"
    );
    // The normal exit path must not report a second exit.
    let quiet = Instant::now() + Duration::from_secs(1);
    while Instant::now() < quiet {
        if let Some(IncomingItem::Event(Event::Exited { .. })) = next(&mut incoming, SHORT).await {
            panic!("a second exited event");
        }
    }
}

#[tokio::test]
async fn terminate_then_respawn_runs_again() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    client
        .request(create("t", testbin(&["sleep", "600"])))
        .await
        .unwrap();
    let before = list(&client).await[0].pid;
    client
        .request(Op::Terminate { name: "t".into() })
        .await
        .unwrap();
    client
        .request(Op::Respawn {
            name: "t".into(),
            cwd: None,
            argv: None,
        })
        .await
        .unwrap();
    let after = list(&client).await;
    assert_eq!(after[0].exit, None);
    assert_ne!(after[0].pid, before);
}

#[tokio::test]
async fn terminate_exited_session_is_noop() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = daemon.connect().await;
    client.subscribe().await.unwrap();
    client
        .request(create("t", testbin(&["exit", "3"])))
        .await
        .unwrap();
    assert_eq!(wait_exited(&mut incoming, "t", SHORT).await, Some(Some(3)));
    client
        .request(Op::Terminate { name: "t".into() })
        .await
        .unwrap();
    let sessions = list(&client).await;
    assert_eq!(sessions[0].exit.as_ref().unwrap().code, Some(3));
}

#[tokio::test]
async fn terminate_unknown_is_not_found() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    let error = daemon_error(
        client
            .request(Op::Terminate {
                name: "nope".into(),
            })
            .await,
    );
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn subscribe_reports_lifecycle() {
    let daemon = TestDaemon::start();
    let (_sub_client, mut sub) = subscribed(&daemon).await;
    let client = daemon.client().await;
    client
        .request(create("s", testbin(&["sleep", "600"])))
        .await
        .unwrap();
    client
        .request(Op::SetLabels {
            name: "s".into(),
            labels: BTreeMap::from([("k".to_string(), "v".to_string())]),
        })
        .await
        .unwrap();
    client.request(Op::Kill { name: "s".into() }).await.unwrap();

    let mut seen = Vec::new();
    let deadline = Instant::now() + SHORT;
    while seen.len() < 3 && Instant::now() < deadline {
        match next(&mut sub, SHORT).await {
            Some(IncomingItem::Event(Event::SessionCreated { session })) => {
                seen.push(("created", session.labels.len()));
            }
            Some(IncomingItem::Event(Event::SessionChanged { session })) => {
                seen.push(("changed", session.labels.len()));
            }
            Some(IncomingItem::Event(Event::SessionRemoved { session })) => {
                seen.push(("removed", session.labels.len()));
            }
            _ => {}
        }
    }
    assert_eq!(seen, vec![("created", 0), ("changed", 1), ("removed", 1)]);
}

#[tokio::test]
async fn shutdown_kills_everything() {
    let mut daemon = TestDaemon::start();
    let client = daemon.client().await;
    for name in ["a", "b"] {
        client
            .request(create(name, testbin(&["sleep", "600"])))
            .await
            .unwrap();
    }
    let pids: Vec<u32> = list(&client).await.iter().map(|s| s.pid).collect();
    assert_eq!(pids.len(), 2);
    client.request(Op::Shutdown).await.unwrap();
    assert!(
        daemon.wait_for_exit(Duration::from_secs(5)).is_some(),
        "the daemon did not exit"
    );
    for pid in pids {
        assert!(wait_gone(pid, Duration::from_secs(5)).await, "{pid} alive");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_slow_kill_does_not_hold_up_input_to_other_sessions() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = daemon.connect().await;
    client
        .request(create("echo", testbin(&["cat"])))
        .await
        .unwrap();
    client.request(attach("echo")).await.unwrap();
    // A program that ignores SIGHUP takes the whole grace period to kill.
    client
        .request(create(
            "stubborn",
            vec![
                "sh".into(),
                "-c".into(),
                "trap '' HUP; while :; do sleep 1; done".into(),
            ],
        ))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let killer = tokio::spawn({
        let client = client.clone();
        async move {
            let started = Instant::now();
            client.kill("stubborn").await.unwrap();
            started.elapsed()
        }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = Instant::now();
    client.input("echo", b"during-kill\r").unwrap();
    let (found, seen) = read_until(&mut incoming, "during-kill", Duration::from_secs(1)).await;
    assert!(found, "saw {:?}", String::from_utf8_lossy(&seen));
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "input waited {:?}",
        started.elapsed()
    );
    assert!(!killer.is_finished(), "the kill should still be running");
    let took = killer.await.unwrap();
    assert!(took >= Duration::from_secs(1), "kill returned in {took:?}");
    assert_eq!(list(&client).await.len(), 1);
}

#[tokio::test]
async fn concurrent_creates_of_one_name_yield_exactly_one_session() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    let attempts: Vec<_> = (0..4)
        .map(|_| {
            let client = client.clone();
            tokio::spawn(async move {
                client
                    .request(create("same", testbin(&["sleep", "600"])))
                    .await
            })
        })
        .collect();
    let mut created = 0;
    for attempt in attempts {
        match attempt.await.unwrap() {
            Ok(_) => created += 1,
            Err(e) => assert_eq!(daemon_error(Err(e)).code, ErrorCode::Duplicate),
        }
    }
    assert_eq!(created, 1);
    assert_eq!(list(&client).await.len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn creating_while_the_daemon_shuts_down_fails_clearly() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    client
        .request(create(
            "stubborn",
            vec![
                "sh".into(),
                "-c".into(),
                "trap '' HUP; while :; do sleep 1; done".into(),
            ],
        ))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let stopper = tokio::spawn({
        let client = daemon.client().await;
        async move { client.shutdown().await }
    });
    tokio::time::sleep(Duration::from_millis(400)).await;
    let late = daemon.client().await;
    let error = daemon_error(
        late.request(create("late", testbin(&["sleep", "600"])))
            .await,
    );
    assert!(error.message.contains("shutting down"), "{}", error.message);
    stopper.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_panic_in_a_session_actor_marks_it_exited() {
    let daemon = TestDaemon::start();
    let (_sub_client, mut sub) = subscribed(&daemon).await;
    let (client, mut incoming) = daemon.connect().await;
    client
        .request(create("p", testbin(&["cat"])))
        .await
        .unwrap();
    client
        .request(create("ok", testbin(&["cat"])))
        .await
        .unwrap();
    client.request(attach("p")).await.unwrap();

    client.input("p", msd::session::TEST_PANIC_INPUT).unwrap();

    assert_eq!(wait_exited(&mut sub, "p", SHORT).await, Some(None));
    // The attached client hears it too.
    assert_eq!(wait_exited(&mut incoming, "p", SHORT).await, Some(None));
    let sessions = list(&client).await;
    let p = sessions.iter().find(|s| s.name == "p").unwrap();
    assert_eq!(p.exit, Some(msd_protocol::ExitInfo { code: None }));
    // Other sessions are untouched, and the dead one can still be removed.
    assert!(
        sessions
            .iter()
            .find(|s| s.name == "ok")
            .unwrap()
            .exit
            .is_none()
    );
    client.request(Op::Kill { name: "p".into() }).await.unwrap();
    assert_eq!(list(&client).await.len(), 1);
}
