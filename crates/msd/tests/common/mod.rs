#![allow(dead_code)]

use msctl::client::{Client, ConnectOptions, Incoming};
use msd_protocol::{CreateParams, Endpoint, Op, endpoint};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// An instance name no other test uses.
pub fn unique_instance() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    format!(
        "t-{}-{}-{:x}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst),
        nanos
    )
}

/// Whether a process with this id is still running.
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // Signal 0 only checks that the process exists.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code) != 0;
            CloseHandle(h);
            ok && code == STILL_ACTIVE as u32
        }
    }
}

/// The daemon's process id, as it reports in `hello`.
pub async fn daemon_pid(client: &Client) -> u32 {
    client
        .request(Op::Hello {
            protocol: msd_protocol::PROTOCOL_VERSION,
            client: "test".into(),
        })
        .await
        .expect("hello")
        .pid
        .expect("pid")
}

pub fn spawn_options(idle: u64) -> ConnectOptions {
    ConnectOptions {
        spawn_if_missing: true,
        msd_path: Some(env!("CARGO_BIN_EXE_msd").into()),
        idle_exit_secs: Some(idle),
        ..Default::default()
    }
}

pub struct TestDaemon {
    pub instance: String,
    child: Child,
}

impl TestDaemon {
    pub fn start() -> TestDaemon {
        TestDaemon::start_instance(&unique_instance())
    }

    pub fn start_instance(instance: &str) -> TestDaemon {
        let instance = instance.to_string();
        let child = Command::new(env!("CARGO_BIN_EXE_msd"))
            .args([
                "--instance",
                &instance,
                "--idle-exit-secs",
                "2",
                "--log-stderr",
            ])
            .stdin(Stdio::null())
            .spawn()
            .expect("start msd");
        let daemon = TestDaemon { instance, child };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !connectable(&daemon.instance) {
            assert!(Instant::now() < deadline, "msd did not start listening");
            std::thread::sleep(Duration::from_millis(20));
        }
        daemon
    }

    /// A client that doesn't read `Incoming`.
    pub async fn client(&self) -> Client {
        self.connect().await.0
    }

    pub async fn connect(&self) -> (Client, Incoming) {
        Client::connect(&self.instance, ConnectOptions::default())
            .await
            .expect("connect")
    }

    /// The exit status, if the daemon exits within `timeout`.
    pub fn wait_for_exit(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for TestDaemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        #[cfg(unix)]
        if let Ok(Endpoint::Unix(path)) = endpoint(&self.instance) {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn connectable(instance: &str) -> bool {
    match endpoint(instance).unwrap() {
        #[cfg(unix)]
        Endpoint::Unix(path) => std::os::unix::net::UnixStream::connect(path).is_ok(),
        #[cfg(windows)]
        Endpoint::Pipe(name) => std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(name)
            .is_ok(),
        #[allow(unreachable_patterns)]
        _ => false,
    }
}

/// A connection with no `Client` on top, for tests of the raw wire.
pub async fn raw_connect(instance: &str) -> Box<dyn RawConn> {
    match endpoint(instance).unwrap() {
        #[cfg(unix)]
        Endpoint::Unix(path) => Box::new(tokio::net::UnixStream::connect(path).await.unwrap()),
        #[cfg(windows)]
        Endpoint::Pipe(name) => {
            use tokio::net::windows::named_pipe::ClientOptions;
            loop {
                match ClientOptions::new().open(&name) {
                    Ok(c) => break Box::new(c),
                    Err(e) if e.raw_os_error() == Some(231) => {
                        tokio::time::sleep(Duration::from_millis(10)).await
                    }
                    Err(e) => panic!("connect: {e}"),
                }
            }
        }
        #[allow(unreachable_patterns)]
        _ => panic!("wrong platform"),
    }
}

pub trait RawConn: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> RawConn for T {}

pub fn testbin(args: &[&str]) -> Vec<String> {
    let mut v = vec![env!("CARGO_BIN_EXE_msd-testbin").to_string()];
    v.extend(args.iter().map(|s| s.to_string()));
    v
}

pub fn create(name: &str, argv: Vec<String>) -> Op {
    Op::Create(CreateParams {
        name: name.to_string(),
        cwd: std::env::temp_dir().display().to_string(),
        argv,
        env: Default::default(),
        cols: 80,
        rows: 24,
        labels: Default::default(),
    })
}

/// Opens a pipe as a plain file, waiting while every instance is busy.
#[cfg(windows)]
pub fn open_pipe(name: &str) -> std::fs::File {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(name)
        {
            Ok(f) => return f,
            Err(e) if e.raw_os_error() == Some(231) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("open {name}: {e}"),
        }
    }
}
