mod common;

use common::{TestDaemon, daemon_pid, pid_alive, spawn_options, unique_instance};
#[cfg(unix)]
use common::{create, testbin};
use msctl::client::Client;
use msd_protocol::Op;
use std::time::{Duration, Instant};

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

#[tokio::test]
async fn client_spawns_daemon_on_demand() {
    let instance = unique_instance();
    let (client, _incoming) = Client::connect(&instance, spawn_options(2)).await.unwrap();
    let reply = client.request(Op::List).await.unwrap();
    assert_eq!(reply.sessions.unwrap().len(), 0);
    client.request(Op::Shutdown).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn spawned_daemon_is_session_leader() {
    let instance = unique_instance();
    msctl::daemon_start::spawn_daemon(env!("CARGO_BIN_EXE_msd").as_ref(), &instance, Some(2))
        .unwrap();
    let (client, _incoming) = Client::connect(&instance, spawn_options(2)).await.unwrap();
    let pid = daemon_pid(&client).await;
    let out = std::process::Command::new("ps")
        .args(["-o", "pgid=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let pgid: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    assert_eq!(pgid, pid, "the daemon should lead its own process group");
    client.request(Op::Shutdown).await.unwrap();
}

#[tokio::test]
async fn idle_daemon_exits() {
    let instance = unique_instance();
    let (client, _incoming) = Client::connect(&instance, spawn_options(2)).await.unwrap();
    let pid = daemon_pid(&client).await;
    drop(client);
    assert!(
        wait_gone(pid, Duration::from_secs(5)).await,
        "idle daemon still alive"
    );

    let instance = unique_instance();
    let (client, _incoming) = Client::connect(&instance, spawn_options(2)).await.unwrap();
    let pid = daemon_pid(&client).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(pid_alive(pid), "daemon with a client must stay up");
    client.request(Op::Shutdown).await.unwrap();
}

#[tokio::test]
async fn concurrent_spawns_yield_one_daemon() {
    let instance = unique_instance();
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let instance = instance.clone();
        tasks.push(tokio::spawn(async move {
            let (client, _incoming) = Client::connect(&instance, spawn_options(2)).await.unwrap();
            let pid = daemon_pid(&client).await;
            (client, pid)
        }));
    }
    let mut pids = Vec::new();
    let mut clients = Vec::new();
    for t in tasks {
        let (client, pid) = t.await.unwrap();
        pids.push(pid);
        clients.push(client);
    }
    assert!(pids.windows(2).all(|w| w[0] == w[1]), "{pids:?}");
    clients[0].request(Op::Shutdown).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn stale_socket_is_replaced() {
    use common::TestDaemon;
    use msd_protocol::{Endpoint, endpoint};
    let instance = unique_instance();
    let Endpoint::Unix(path) = endpoint(&instance).unwrap() else {
        panic!("unix endpoint expected");
    };
    {
        use std::os::unix::fs::DirBuilderExt;
        // Private, like the daemon makes it; it refuses anything looser.
        let _ = std::fs::DirBuilder::new()
            .mode(0o700)
            .create(path.parent().unwrap());
    }
    // Bind, then drop the listener without unlinking: a socket file nobody serves.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    assert!(path.exists());
    // A child forked by a parallel test can hold a copy of the closed listener for a moment,
    // which would make the socket look alive. Wait until nothing answers.
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::os::unix::net::UnixStream::connect(&path).is_ok() {
        assert!(
            Instant::now() < deadline,
            "the stale socket keeps answering"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let daemon = TestDaemon::start_instance(&instance);
    let client = daemon.client().await;
    assert!(client.request(Op::List).await.is_ok());
}

#[tokio::test]
async fn pid_file_holds_daemon_pid() {
    let mut daemon = TestDaemon::start();
    let client = daemon.client().await;
    let path = msd_protocol::endpoint::pid_file(&daemon.instance).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.ends_with('\n'));
    assert_eq!(
        written.trim().parse::<u32>().unwrap(),
        daemon_pid(&client).await
    );
    client.request(Op::Shutdown).await.unwrap();
    assert!(daemon.wait_for_exit(Duration::from_secs(5)).is_some());
    assert!(!path.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn sigterm_ends_sessions_and_daemon() {
    let mut daemon = TestDaemon::start();
    let client = daemon.client().await;
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("grandchild.pid");
    client
        .request(create(
            "g",
            testbin(&["grandchild", &pidfile.display().to_string()]),
        ))
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let grandchild: u32 = loop {
        if let Some(pid) = std::fs::read_to_string(&pidfile)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "no grandchild pid");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let pid = daemon_pid(&client).await;
    // SAFETY: plain kill(2) on the daemon's pid.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    let status = daemon
        .wait_for_exit(Duration::from_secs(5))
        .expect("daemon exited");
    assert!(status.success(), "{status:?}");
    assert!(wait_gone(grandchild, Duration::from_secs(5)).await);
}
