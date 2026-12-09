#![allow(dead_code)]

use msctl::client::{Client, ConnectOptions, Incoming};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A real `msd` running inside the test process.
pub struct InProcDaemon {
    pub instance: String,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
    /// The daemon runs on its own runtime: `run` returns on shutdown but its connection tasks
    /// don't, so only dropping the runtime closes the clients' connections as a dead process would.
    runtime: tokio::runtime::Runtime,
}

fn options() -> ConnectOptions {
    ConnectOptions {
        spawn_if_missing: false,
        client_name: "core-tests".into(),
        ..ConnectOptions::default()
    }
}

impl InProcDaemon {
    pub async fn start() -> Self {
        let instance = format!(
            "core-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        );
        let config = msd::config::Config {
            idle_exit: Duration::from_secs(30),
            ..msd::config::Config::new(instance.clone())
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("daemon runtime");
        let task = runtime.spawn(msd::server::run(config));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match Client::connect(&instance, options()).await {
                Ok(_) => break,
                Err(e) if Instant::now() > deadline => panic!("daemon did not start: {e}"),
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
        InProcDaemon {
            instance,
            task,
            runtime,
        }
    }

    pub async fn client(&self) -> (Client, Incoming) {
        Client::connect(&self.instance, options())
            .await
            .expect("connect to in-process daemon")
    }

    pub async fn stop(self) {
        let (client, _incoming) = self.client().await;
        let _ = client.shutdown().await;
        let _ = tokio::time::timeout(Duration::from_secs(10), self.task).await;
        self.runtime.shutdown_background();
        // Best effort: the daemon leaves its (empty) state folder behind.
        if let Ok(dir) = msd_protocol::state_dir(&self.instance) {
            let _ = std::fs::remove_dir(dir);
        }
    }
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
