mod common;

use common::{TestDaemon, raw_connect};
use msd_protocol::{
    ErrorCode, Frame, FrameDecoder, Op, PROTOCOL_VERSION, Request, Response, ServerMessage, encode,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn send(conn: &mut Box<dyn common::RawConn>, id: u64, op: Op) {
    let json = serde_json::to_vec(&Request { id, op }).unwrap();
    let mut bytes = Vec::new();
    encode(&Frame::Json(json), &mut bytes).unwrap();
    conn.write_all(&bytes).await.unwrap();
}

/// The next response, or `None` if the connection closed first.
async fn read_response(conn: &mut Box<dyn common::RawConn>) -> Option<Response> {
    let mut decoder = FrameDecoder::new();
    let mut buf = [0u8; 4096];
    loop {
        if let Some(Frame::Json(json)) = decoder.next_frame().unwrap() {
            let ServerMessage::Response(r) = ServerMessage::parse(&json).unwrap() else {
                panic!("expected a response");
            };
            return Some(r);
        }
        let n = conn.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            return None;
        }
        decoder.push(&buf[..n]);
    }
}

#[tokio::test]
async fn hello_reports_protocol_and_pid() {
    let daemon = TestDaemon::start();
    let mut conn = raw_connect(&daemon.instance).await;
    send(
        &mut conn,
        1,
        Op::Hello {
            protocol: PROTOCOL_VERSION,
            client: "test".into(),
        },
    )
    .await;
    let r = read_response(&mut conn).await.unwrap();
    assert!(r.ok);
    assert_eq!(r.body.protocol, Some(1));
    assert!(r.body.pid.is_some());
    assert!(!r.body.daemon_version.unwrap().is_empty());
}

#[tokio::test]
async fn version_mismatch_is_reported() {
    let daemon = TestDaemon::start();
    let mut conn = raw_connect(&daemon.instance).await;
    send(
        &mut conn,
        1,
        Op::Hello {
            protocol: 99,
            client: "test".into(),
        },
    )
    .await;
    let r = read_response(&mut conn).await.unwrap();
    assert!(!r.ok);
    assert_eq!(r.error.unwrap().code, ErrorCode::VersionMismatch);
    assert_eq!(r.body.protocol, Some(1));
    let mut buf = [0u8; 16];
    assert_eq!(
        conn.read(&mut buf).await.unwrap_or(0),
        0,
        "connection should close"
    );
}

#[tokio::test]
async fn list_is_empty() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    let body = client.request(Op::List).await.unwrap();
    assert_eq!(body.sessions, Some(vec![]));
}

#[tokio::test]
async fn requests_are_correlated() {
    let daemon = TestDaemon::start();
    let client = std::sync::Arc::new(daemon.client().await);
    let tasks: Vec<_> = (0..50)
        .map(|_| {
            let client = client.clone();
            tokio::spawn(async move { client.request(Op::List).await })
        })
        .collect();
    for task in tasks {
        let body = task.await.unwrap().unwrap();
        assert_eq!(body.sessions, Some(vec![]));
    }
}

#[tokio::test]
async fn shutdown_stops_daemon() {
    let mut daemon = TestDaemon::start();
    let client = daemon.client().await;
    client.request(Op::Shutdown).await.unwrap();
    let status = daemon
        .wait_for_exit(Duration::from_secs(3))
        .expect("daemon exits");
    assert!(status.success());
}

#[tokio::test]
async fn second_daemon_exits_quietly() {
    let daemon = TestDaemon::start();
    let mut second = std::process::Command::new(env!("CARGO_BIN_EXE_msd"))
        .args(["--instance", &daemon.instance, "--log-stderr"])
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let status = loop {
        if let Some(s) = second.try_wait().unwrap() {
            break s;
        }
        if std::time::Instant::now() > deadline {
            let _ = second.kill();
            panic!("second daemon did not exit");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(status.success());
    let client = daemon.client().await;
    assert_eq!(
        client.request(Op::List).await.unwrap().sessions,
        Some(vec![])
    );
}

async fn hello(conn: &mut Box<dyn common::RawConn>) {
    send(
        conn,
        1,
        Op::Hello {
            protocol: PROTOCOL_VERSION,
            client: "test".into(),
        },
    )
    .await;
    assert!(read_response(conn).await.unwrap().ok);
}

async fn send_json(conn: &mut Box<dyn common::RawConn>, json: &str) {
    let mut bytes = Vec::new();
    encode(&Frame::Json(json.as_bytes().to_vec()), &mut bytes).unwrap();
    conn.write_all(&bytes).await.unwrap();
}

#[tokio::test]
async fn an_unknown_op_is_answered_and_the_connection_survives() {
    let daemon = TestDaemon::start();
    let mut conn = raw_connect(&daemon.instance).await;
    hello(&mut conn).await;
    send_json(&mut conn, r#"{"id":9,"op":"from_the_future","x":1}"#).await;
    let r = read_response(&mut conn)
        .await
        .expect("a reply, not a close");
    assert_eq!(r.id, 9);
    assert!(!r.ok);
    let error = r.error.unwrap();
    assert_eq!(error.code, ErrorCode::Invalid);
    assert!(
        error.message.contains("unknown op from_the_future"),
        "{}",
        error.message
    );
    send(&mut conn, 10, Op::List).await;
    let r = read_response(&mut conn).await.unwrap();
    assert_eq!((r.id, r.ok), (10, true));
}

#[tokio::test]
async fn a_malformed_request_is_answered_and_the_connection_survives() {
    let daemon = TestDaemon::start();
    let mut conn = raw_connect(&daemon.instance).await;
    hello(&mut conn).await;
    // A known op with a missing field, then something that isn't a request at all.
    send_json(&mut conn, r#"{"id":11,"op":"resize","name":"a"}"#).await;
    let r = read_response(&mut conn).await.expect("a reply");
    assert_eq!((r.id, r.ok), (11, false));
    assert_eq!(r.error.unwrap().code, ErrorCode::Invalid);
    send_json(&mut conn, r#"[1,2,3]"#).await;
    let r = read_response(&mut conn).await.expect("a reply");
    assert_eq!((r.id, r.ok), (0, false));
    assert_eq!(r.error.unwrap().code, ErrorCode::Invalid);
    send(&mut conn, 12, Op::List).await;
    assert!(read_response(&mut conn).await.unwrap().ok);
}

#[tokio::test]
async fn a_frame_that_is_not_json_closes_the_connection() {
    let daemon = TestDaemon::start();
    let mut conn = raw_connect(&daemon.instance).await;
    hello(&mut conn).await;
    send_json(&mut conn, "this is not json").await;
    assert!(read_response(&mut conn).await.is_none());
}

/// Runs a daemon with its log on a pipe, creates, respawns and kills a session, makes one
/// failing create, shuts the daemon down and returns what it logged.
async fn logged(rust_log: Option<&str>, argv: Vec<String>, kill_name: &str) -> String {
    use std::process::Stdio;
    let instance = common::unique_instance();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_msd"));
    command
        .args([
            "--instance",
            &instance,
            "--idle-exit-secs",
            "2",
            "--log-stderr",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::piped());
    match rust_log {
        Some(filter) => command.env("RUST_LOG", filter),
        None => command.env_remove("RUST_LOG"),
    };
    let mut child = command.spawn().unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let client = loop {
        match msctl::client::Client::connect(&instance, Default::default()).await {
            Ok((client, _)) => break client,
            Err(_) if std::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await
            }
            Err(e) => panic!("connect: {e}"),
        }
    };
    let Op::Create(params) = common::create(kill_name, argv) else {
        unreachable!()
    };
    client.create(params).await.unwrap();
    client.respawn(kill_name, None, None).await.unwrap();
    client.kill(kill_name).await.unwrap();
    let bad = client
        .create(match common::create("bad name!", vec!["x".into()]) {
            Op::Create(p) => p,
            _ => unreachable!(),
        })
        .await;
    assert!(bad.is_err());
    client.shutdown().await.unwrap();
    drop(client);
    child.wait().unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut text).unwrap();
    text
}

#[tokio::test]
async fn the_log_records_session_lifecycle() {
    let text = logged(None, common::testbin(&["sleep", "600"]), "s").await;
    for needle in [
        "daemon starting",
        "session created",
        "session respawned",
        "session killed",
        "cannot start session",
        "daemon stopped",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
}

#[tokio::test]
async fn rust_log_filters_the_log() {
    let text = logged(Some("warn"), common::testbin(&["sleep", "600"]), "s").await;
    assert!(!text.contains("session created"), "{text}");
    assert!(text.contains("cannot start session"), "{text}");
}
