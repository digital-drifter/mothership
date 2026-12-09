//! The client library against a real daemon: sharing, cancellation and bounded output.

mod common;

use common::{TestDaemon, create, testbin};
use msctl::client::{Client, ConnectOptions, Incoming, IncomingItem};
use msd_protocol::{DetachReason, Event};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

async fn read_until(
    incoming: &mut Incoming,
    session: &str,
    needle: &str,
    within: Duration,
) -> bool {
    let deadline = Instant::now() + within;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        let left = deadline - Instant::now();
        if let Ok(Some(IncomingItem::Output { session: s, data })) =
            tokio::time::timeout(left, incoming.next()).await
            && s == session
        {
            seen.extend_from_slice(&data);
            if String::from_utf8_lossy(&seen).contains(needle) {
                return true;
            }
        }
    }
    false
}

#[tokio::test]
async fn a_clone_works_from_two_tasks_at_once() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = daemon.connect().await;
    client
        .create(match create("a", testbin(&["cat"])) {
            msd_protocol::Op::Create(p) => p,
            _ => unreachable!(),
        })
        .await
        .unwrap();
    client.attach("a", None).await.unwrap();
    let mut tasks = Vec::new();
    for t in 0..2 {
        let client = client.clone();
        tasks.push(tokio::spawn(async move {
            for i in 0..100 {
                client.list().await.unwrap();
                let labels = BTreeMap::from([(format!("k{t}"), i.to_string())]);
                let info = client.set_labels("a", labels).await.unwrap();
                assert_eq!(info.labels[&format!("k{t}")], i.to_string());
                client.input("a", format!("t{t}-{i}\r").as_bytes()).unwrap();
            }
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    assert!(read_until(&mut incoming, "a", "t0-99", Duration::from_secs(10)).await);
}

#[tokio::test]
async fn dropped_requests_never_corrupt_the_connection() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = daemon.connect().await;
    let params = match create("a", testbin(&["cat"])) {
        msd_protocol::Op::Create(p) => p,
        _ => unreachable!(),
    };
    client.create(params).await.unwrap();
    client.attach("a", None).await.unwrap();

    // Large inputs keep the writer busy while requests are dropped mid-way.
    let load = tokio::spawn({
        let client = client.clone();
        async move {
            for _ in 0..10 {
                // Short lines: a terminal discards an over-long unfinished line.
                client
                    .input("a", &b"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\r".repeat(300))
                    .unwrap();
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
    });
    for i in 0..300u64 {
        let wait = Duration::from_micros(i % 40 * 25);
        let _ = tokio::time::timeout(wait, client.list()).await;
        let _ = tokio::time::timeout(wait, client.set_labels("a", BTreeMap::new())).await;
    }
    load.await.unwrap();

    // Still in step: a request is answered and input still reaches the program whole.
    assert_eq!(client.list().await.unwrap().len(), 1);
    client.input("a", b"marker-after-drops\r").unwrap();
    assert!(
        read_until(
            &mut incoming,
            "a",
            "marker-after-drops",
            Duration::from_secs(30)
        )
        .await
    );
}

#[tokio::test]
async fn overflowing_one_session_detaches_it_and_leaves_the_rest_working() {
    let daemon = TestDaemon::start();
    let (client, mut incoming) = Client::connect(
        &daemon.instance,
        ConnectOptions {
            max_incoming_bytes: 64 * 1024,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    for (name, argv) in [
        ("calm", testbin(&["cat"])),
        // Bulk writes: on Windows, ConPTY turns many tiny writes (like `counter`) into screen
        // updates at only ~25 KB/s, which reaches the 64 KiB limit too slowly to test reliably.
        ("flood", testbin(&["burst", "50"])),
    ] {
        let params = match create(name, argv) {
            msd_protocol::Op::Create(p) => p,
            _ => unreachable!(),
        };
        client.create(params).await.unwrap();
        client.attach(name, None).await.unwrap();
    }

    // Nothing reads `incoming` while the flood passes the limit; the connection stays live.
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        tokio::time::timeout(Duration::from_secs(2), client.list())
            .await
            .expect("requests must keep being answered")
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    client.input("calm", b"still-here\r").unwrap();

    let mut flood_after_detach = false;
    let mut detached = false;
    let mut echoed = false;
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !(detached && echoed) {
        match tokio::time::timeout(Duration::from_millis(500), incoming.next()).await {
            Ok(Some(IncomingItem::Output { session, data })) if session == "calm" => {
                seen.extend_from_slice(&data);
                echoed = String::from_utf8_lossy(&seen).contains("still-here");
            }
            Ok(Some(IncomingItem::Output { session, .. })) if session == "flood" => {
                flood_after_detach |= detached;
            }
            Ok(Some(IncomingItem::Event(Event::Detached { name, reason }))) => {
                assert_eq!((name.as_str(), reason), ("flood", DetachReason::Slow));
                detached = true;
            }
            _ => {}
        }
    }
    assert!(detached, "no synthetic detached event");
    assert!(echoed, "the other session stopped working");
    assert!(
        !flood_after_detach,
        "output for the detached session kept coming"
    );
    // Replies still flow, and the flooded session can be taken over again.
    client.kill("flood").await.unwrap();
    assert_eq!(client.list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn client_terminate_helper() {
    let daemon = TestDaemon::start();
    let client = daemon.client().await;
    client
        .create(match create("t", testbin(&["sleep", "600"])) {
            msd_protocol::Op::Create(p) => p,
            _ => unreachable!(),
        })
        .await
        .unwrap();
    client.terminate("t").await.unwrap();
    let sessions = client.list().await.unwrap();
    assert_eq!(sessions.len(), 1);
    assert!(sessions[0].exit.is_some());
}
