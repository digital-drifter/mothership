mod common;

use common::{pid_alive, testbin};
use msd::spawn::{SpawnSpec, Spawned, spawn};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn spec(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> SpawnSpec {
    SpawnSpec {
        cwd: cwd.to_path_buf(),
        argv: testbin(args),
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<BTreeMap<_, _>>(),
        cols: 80,
        rows: 24,
    }
}

/// Reads the PTY on a thread and sends what arrives. ConPTY asks the terminal for the cursor
/// position at startup and holds the program until it is answered, as the daemon will, so this
/// answers every such query.
fn pump(spawned: &mut Spawned) -> mpsc::Receiver<Vec<u8>> {
    let mut reader = std::mem::replace(&mut spawned.reader, Box::new(std::io::empty()));
    let mut writer = std::mem::replace(&mut spawned.writer, Box::new(std::io::sink()));
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            let chunk = buf[..n].to_vec();
            if chunk.windows(4).any(|w| w == b"\x1b[6n") {
                let _ = writer.write_all(b"\x1b[1;1R");
                let _ = writer.flush();
            }
            if tx.send(chunk).is_err() {
                break;
            }
        }
    });
    rx
}

/// Output until `needle` appears or 5 s pass.
fn read_until(spawned: &mut Spawned, needle: &str) -> String {
    let rx = pump(spawned);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut text = String::new();
    while !text.contains(needle) {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(chunk) => text.push_str(&String::from_utf8_lossy(&chunk)),
            Err(_) => break,
        }
    }
    text
}

#[test]
fn spawned_program_sees_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("Mes Projets é");
    std::fs::create_dir(&cwd).unwrap();
    let mut spawned = spawn(&spec(&cwd, &["pwd"], &[])).unwrap();
    let wanted = "Mes Projets é";
    let text = read_until(&mut spawned, wanted);
    assert!(text.contains(wanted), "output: {text:?}");
    // The whole path, with its canonical spelling (macOS /private, Windows short names).
    let line = text
        .lines()
        .find(|l| l.contains(wanted))
        .unwrap()
        .trim()
        .to_string();
    let start = line
        .find(['/', '\\'])
        .map(|i| i.saturating_sub(2))
        .unwrap_or(0);
    let printed = line[start..].trim_start_matches(|c: char| !c.is_alphanumeric() && c != '/');
    let printed = Path::new(printed.trim()).canonicalize();
    if let Ok(printed) = printed {
        assert_eq!(printed, cwd.canonicalize().unwrap());
    }
    spawned.tree.kill_tree();
}

#[test]
fn spawned_program_sees_term_default() {
    let dir = tempfile::tempdir().unwrap();
    let mut spawned = spawn(&spec(dir.path(), &["env", "TERM"], &[])).unwrap();
    let text = read_until(&mut spawned, "xterm-256color");
    assert!(text.contains("xterm-256color"), "output: {text:?}");
    spawned.tree.kill_tree();
}

#[test]
fn spawned_program_sees_env_override() {
    let dir = tempfile::tempdir().unwrap();
    let mut spawned = spawn(&spec(dir.path(), &["env", "TERM"], &[("TERM", "xterm")])).unwrap();
    let text = read_until(&mut spawned, "xterm\r");
    assert!(text.contains("xterm\r"), "output: {text:?}");
    assert!(!text.contains("256color"), "output: {text:?}");
    spawned.tree.kill_tree();
}

#[test]
fn exit_code_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut spawned = spawn(&spec(dir.path(), &["exit", "3"], &[])).unwrap();
    let _output = pump(&mut spawned);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let code = spawned.tree.wait();
        let _ = tx.send(code);
        // Keep the PTY open until the wait is over.
        drop(spawned.master);
    });
    let code = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("wait() hung");
    assert_eq!(code, Some(3));
}

#[test]
fn unknown_program_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = spec(dir.path(), &[], &[]);
    s.argv = vec!["no-such-program-anywhere".into()];
    match spawn(&s) {
        Err(msd::spawn::SpawnError::NotFound { program, .. }) => {
            assert_eq!(program, "no-such-program-anywhere")
        }
        other => panic!("expected NotFound, got {:?}", other.err()),
    }
}

#[cfg(unix)]
#[test]
fn killed_by_signal_reports_none() {
    let dir = tempfile::tempdir().unwrap();
    let mut spawned = spawn(&spec(dir.path(), &["sleep", "60"], &[])).unwrap();
    spawned.tree.kill_tree();
    assert_eq!(spawned.tree.wait(), None);
    assert!(spawned.tree.try_wait().is_some());
    spawned.tree.kill_tree(); // idempotent
}

#[test]
fn kill_tree_kills_grandchild() {
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("grandchild.pid");
    let mut spawned = spawn(&spec(
        dir.path(),
        &["grandchild", pidfile.to_str().unwrap()],
        &[],
    ))
    .unwrap();
    let _output = pump(&mut spawned);
    let deadline = Instant::now() + Duration::from_secs(5);
    let grandchild: u32 = loop {
        if let Some(pid) = std::fs::read_to_string(&pidfile)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "no pidfile");
        std::thread::sleep(Duration::from_millis(20));
    };
    let child = spawned.tree.pid();
    assert!(pid_alive(grandchild));
    spawned.tree.kill_tree();
    let deadline = Instant::now() + Duration::from_secs(5);
    while pid_alive(child) || pid_alive(grandchild) {
        assert!(Instant::now() < deadline, "process tree still alive");
        std::thread::sleep(Duration::from_millis(20));
    }
    spawned.tree.kill_tree(); // idempotent
}

#[cfg(windows)]
#[test]
fn cmd_shim_runs() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("hello.cmd"), "@echo shim-ok %1\r\n").unwrap();
    let mut s = spec(dir.path(), &[], &[]);
    s.argv = vec!["hello".into(), "x y".into()];
    s.env
        .insert("PATH".into(), dir.path().display().to_string());
    let mut spawned = spawn(&s).unwrap();
    let text = read_until(&mut spawned, "shim-ok \"x y\"");
    assert!(text.contains("shim-ok \"x y\""), "output: {text:?}");
}

#[cfg(windows)]
#[test]
fn cmd_shim_keeps_arguments_literal() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("lit.cmd"),
        "@echo [%1] [%2] [%3] [%4] [%5]\r\n",
    )
    .unwrap();
    let mut s = spec(dir.path(), &[], &[]);
    s.argv = ["lit", "a&b", "%PATH%", "q\"q", "a^b", "!PATH!"]
        .iter()
        .map(|a| a.to_string())
        .collect();
    s.env
        .insert("PATH".into(), dir.path().display().to_string());
    let mut spawned = spawn(&s).unwrap();
    // `!PATH!` stays literal even if the machine turns on delayed expansion for cmd.
    let needle = "[\"a&b\"] [\"%PATH%\"] [\"q\"\"q\"] [\"a^b\"] [\"!PATH!\"]";
    let text = read_until(&mut spawned, needle);
    assert!(text.contains(needle), "output: {text:?}");
    assert!(!text.contains("not recognized"), "output: {text:?}");
}

#[cfg(windows)]
#[test]
fn cmd_shim_rejects_line_breaks() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lit.cmd"), "@echo %1\r\n").unwrap();
    let mut s = spec(dir.path(), &[], &[]);
    s.argv = vec!["lit".into(), "a\nb".into()];
    s.env
        .insert("PATH".into(), dir.path().display().to_string());
    match spawn(&s) {
        Err(msd::spawn::SpawnError::Io(e)) => {
            assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput)
        }
        other => panic!("expected InvalidInput, got {:?}", other.err()),
    }
}
