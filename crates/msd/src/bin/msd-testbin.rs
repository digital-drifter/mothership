//! A tiny cross-platform program the daemon's tests run inside sessions.

use std::io::{IsTerminal, Read, Write};
use std::time::Duration;

fn out(bytes: &[u8]) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(bytes);
    let _ = stdout.flush();
}

fn sleep(secs: u64) {
    std::thread::sleep(Duration::from_secs(secs));
}

fn arg(args: &[String], i: usize) -> &str {
    args.get(i).map(String::as_str).unwrap_or_else(|| {
        eprintln!("msd-testbin: missing argument");
        std::process::exit(2)
    })
}

fn number<T: std::str::FromStr>(args: &[String], i: usize) -> T {
    arg(args, i).parse().unwrap_or_else(|_| {
        eprintln!("msd-testbin: bad number");
        std::process::exit(2)
    })
}

#[cfg(unix)]
fn raw_mode() {
    // SAFETY: termios is plain data and the calls only touch stdin's terminal settings.
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(0, &mut t) == 0 {
            libc::cfmakeraw(&mut t);
            libc::tcsetattr(0, libc::TCSANOW, &t);
        }
    }
}

/// No line editing, no echo, and escape sequences delivered as typed, so a terminal's reply
/// to a query reaches `read` at once instead of waiting for Enter.
#[cfg(windows)]
fn raw_mode() {
    use windows_sys::Win32::System::Console::{
        ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
        ENABLE_VIRTUAL_TERMINAL_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE,
        SetConsoleMode,
    };
    // SAFETY: the calls only read and set the console mode of this process's stdin.
    unsafe {
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode = 0u32;
        if GetConsoleMode(handle, &mut mode) != 0 {
            mode &= !(ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT);
            mode |= ENABLE_VIRTUAL_TERMINAL_INPUT;
            SetConsoleMode(handle, mode);
        }
    }
}

fn query() {
    out(b"\x1b[6n");
    if std::io::stdin().is_terminal() {
        raw_mode();
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reply = Vec::new();
        let mut byte = [0u8; 1];
        while let Ok(1) = std::io::stdin().read(&mut byte) {
            reply.push(byte[0]);
            if byte[0] == b'R' {
                break;
            }
        }
        let _ = tx.send(reply);
    });
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(reply) => {
            let escaped: String = reply
                .iter()
                .flat_map(|b| std::ascii::escape_default(*b))
                .map(char::from)
                .collect();
            out(format!("got:{escaped}").as_bytes());
        }
        Err(_) => out(b"timeout"),
    }
    sleep(30);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match arg(&args, 0) {
        "echo" => out(arg(&args, 1).as_bytes()),
        "exit" => std::process::exit(number(&args, 1)),
        "sleep" => sleep(number(&args, 1)),
        "counter" => {
            let n: u64 = number(&args, 1);
            let delay: u64 = number(&args, 2);
            for i in 1..=n {
                out(format!("{i}\r\n").as_bytes());
                std::thread::sleep(Duration::from_millis(delay));
            }
        }
        "burst" => {
            let megabytes: usize = number(&args, 1);
            let line = format!("{}\r\n", "abcdefghijklmnopqrstuvwxyz0123456789".repeat(2));
            let chunk = line.repeat(1024);
            let total = megabytes * 1024 * 1024;
            let mut written = 0;
            while written < total {
                out(chunk.as_bytes());
                written += chunk.len();
            }
        }
        "cat" => {
            let mut stdin = std::io::stdin().lock();
            let mut buf = [0u8; 4096];
            while let Ok(n) = stdin.read(&mut buf) {
                if n == 0 {
                    break;
                }
                out(&buf[..n]);
            }
        }
        "pwd" => {
            let cwd = std::env::current_dir().map(|p| p.display().to_string());
            out(format!("{}\r\n", cwd.unwrap_or_default()).as_bytes());
            sleep(30);
        }
        "env" => {
            let value = std::env::var(arg(&args, 1)).unwrap_or_default();
            out(format!("{value}\r\n").as_bytes());
            sleep(30);
        }
        "grandchild" => {
            let exe = std::env::current_exe().expect("current_exe");
            let mut child = std::process::Command::new(exe)
                .args(["sleep", "600"])
                .spawn()
                .expect("spawn grandchild");
            std::fs::write(arg(&args, 1), child.id().to_string()).expect("write pidfile");
            // An optional marker lets a test see the screen before the tree is ended.
            if let Some(text) = args.get(2) {
                out(format!("{text}\r\n").as_bytes());
            }
            let _ = child.wait();
        }
        "query" => query(),
        other => {
            eprintln!("msd-testbin: unknown subcommand {other}");
            std::process::exit(2);
        }
    }
}
