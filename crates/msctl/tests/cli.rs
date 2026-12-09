//! Runs the real `msctl` binary against a real `msd`. Needs `cargo test --workspace` so both exist.

use msd_protocol::SessionInfo;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn sibling(name: &str) -> PathBuf {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_msctl"));
    let path = exe
        .parent()
        .unwrap()
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    assert!(
        path.exists(),
        "{} is missing: run with --workspace so every binary is built",
        path.display()
    );
    path
}

/// An instance whose daemon is shut down when the test ends, even on failure.
struct Instance(String);

impl Instance {
    fn new() -> Instance {
        Instance(format!(
            "cli-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ))
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_msctl"));
        cmd.env("MSD_PATH", sibling("msd"))
            .args(["-L", &self.0])
            .args(args);
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "msctl {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn sessions(&self) -> Vec<SessionInfo> {
        serde_json::from_str(&self.ok(&["ls", "--json"])).unwrap()
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = self.run(&["shutdown"]);
    }
}

fn testbin() -> String {
    sibling("msd-testbin").to_string_lossy().into_owned()
}

#[test]
fn new_ls_kill_round_trip() {
    let i = Instance::new();
    i.ok(&["new", "a", "--", &testbin(), "sleep", "600"]);
    let ls = i.ok(&["ls"]);
    assert!(ls.starts_with("NAME"), "{ls}");
    assert!(ls.contains("STATE") && ls.contains("SIZE") && ls.contains("LABELS"));
    let row = ls.lines().find(|l| l.starts_with('a')).expect(&ls);
    assert!(row.contains("running") && row.contains("200x50"), "{row}");
    i.ok(&["kill", "a"]);
    assert!(!i.ok(&["ls"]).lines().any(|l| l.starts_with('a')));
}

#[test]
fn ls_json_is_parseable() {
    let i = Instance::new();
    i.ok(&[
        "new",
        "j",
        "-x",
        "90",
        "-y",
        "30",
        "--",
        &testbin(),
        "sleep",
        "600",
    ]);
    let sessions = i.sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].name, "j");
    assert_eq!((sessions[0].cols, sessions[0].rows), (90, 30));
}

fn wait_for_capture(i: &Instance, name: &str, needle: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if i.ok(&["capture", name]).contains(needle) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
fn send_and_capture() {
    let i = Instance::new();
    i.ok(&["new", "c", "--", &testbin(), "cat"]);
    i.ok(&["send", "c", "hello\r"]);
    assert!(wait_for_capture(&i, "c", "hello"));
    i.ok(&["send", "c", "--hex", "6279650d"]);
    assert!(wait_for_capture(&i, "c", "bye"));
    i.ok(&["send", "c", "--ctrl-c"]);
}

#[test]
fn labels_set_and_shown() {
    let i = Instance::new();
    i.ok(&["new", "c", "-l", "a=b", "--", &testbin(), "sleep", "600"]);
    i.ok(&["label", "c", "project=x"]);
    let ls = i.ok(&["ls"]);
    assert!(ls.contains("project=x") && ls.contains("a=b"), "{ls}");
    i.ok(&["label", "c", "project="]);
    assert!(!i.ok(&["ls"]).contains("project=x"));
}

#[test]
fn errors_exit_1() {
    let i = Instance::new();
    let out = i.run(&["kill", "nope"]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("not_found") || err.contains("nope"), "{err}");
    assert!(out.stdout.is_empty());
}

#[test]
fn no_daemon_ls_is_friendly() {
    let i = Instance::new();
    let out = i.run(&["ls"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("no daemon running"));
    let out = i.run(&["shutdown"]);
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn record_writes_output() {
    let i = Instance::new();
    i.ok(&["new", "r", "--", &testbin(), "counter", "200", "20"]);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("rec.bin");
    let mut child = i
        .command(&["record", "r", file.to_str().unwrap()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(3));
    child.kill().unwrap();
    child.wait().unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("\r\n"), "{text:?}");
    assert!(text.chars().any(|c| c.is_ascii_digit()), "{text:?}");
}

#[test]
fn daemon_survives_msctl_exit() {
    let i = Instance::new();
    let first = i.ok(&["daemon-pid"]);
    i.ok(&["new", "s", "--", &testbin(), "sleep", "600"]);
    std::thread::sleep(Duration::from_secs(2));
    assert!(i.sessions().iter().any(|s| s.name == "s"));
    assert_eq!(i.ok(&["daemon-pid"]), first);
    assert!(first.trim().parse::<u32>().is_ok(), "{first}");
}

#[cfg(unix)]
#[test]
fn record_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let i = Instance::new();
    i.ok(&["new", "p", "--", &testbin(), "sleep", "600"]);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("rec.bin");
    let mut child = i
        .command(&["record", "p", file.to_str().unwrap()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(1));
    child.kill().unwrap();
    child.wait().unwrap();
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "mode {mode:o}");
}

#[test]
fn attach_with_input_ended_detaches_and_leaves_the_session() {
    let i = Instance::new();
    i.ok(&["new", "e", "--", &testbin(), "sleep", "600"]);
    let out = i
        .command(&["attach", "e"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("input ended"));
    let sessions = i.sessions();
    assert!(sessions.iter().any(|s| s.name == "e" && s.exit.is_none()));
}
