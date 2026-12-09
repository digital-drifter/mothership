//! Killing a session's whole process group on Unix.

use portable_pty::Child;
use std::time::{Duration, Instant};

const GRACE: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);

/// The program a session runs and everything it started. portable-pty makes the child a
/// session leader with the PTY as its controlling terminal, so its process group id is its pid.
pub struct ProcessTree {
    child: Box<dyn Child + Send + Sync>,
    pid: u32,
    killed: bool,
}

fn exit_code(status: portable_pty::ExitStatus) -> Option<i32> {
    if status.signal().is_some() {
        None
    } else {
        Some(status.exit_code() as i32)
    }
}

impl ProcessTree {
    pub(super) fn new(child: Box<dyn Child + Send + Sync>) -> std::io::Result<ProcessTree> {
        let pid = child
            .process_id()
            .ok_or_else(|| std::io::Error::other("the child has no process id"))?;
        Ok(ProcessTree {
            child,
            pid,
            killed: false,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    fn group_gone(&self) -> bool {
        // SAFETY: signal 0 only checks that the group exists.
        let rc = unsafe { libc::killpg(self.pid as libc::pid_t, 0) };
        rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }

    /// Ends the child and everything in its group: SIGHUP, up to 2 s for the group to go,
    /// then SIGKILL. Safe to call again, or after the process has exited.
    pub fn kill_tree(&mut self) {
        if self.killed {
            return;
        }
        self.killed = true;
        let pgid = self.pid as libc::pid_t;
        // SAFETY: plain signal delivery to the group this process leads.
        unsafe { libc::killpg(pgid, libc::SIGHUP) };
        let deadline = Instant::now() + GRACE;
        loop {
            // A zombie leader still counts as a member of the group, so reap it.
            let _ = self.child.try_wait();
            if self.group_gone() {
                return;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(POLL);
        }
        // SAFETY: as above.
        unsafe { libc::killpg(pgid, libc::SIGKILL) };
        let deadline = Instant::now() + GRACE;
        while Instant::now() < deadline {
            let _ = self.child.try_wait();
            if self.group_gone() {
                return;
            }
            std::thread::sleep(POLL);
        }
    }

    /// Waits for the child. `None` means a signal ended it (or waiting failed).
    pub fn wait(&mut self) -> Option<i32> {
        self.child.wait().ok().and_then(exit_code)
    }

    /// `None` while the child runs; otherwise its exit code (`Some(None)` if a signal ended it).
    pub fn try_wait(&mut self) -> Option<Option<i32>> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(exit_code(status)),
            Ok(None) => None,
            Err(_) => Some(None),
        }
    }
}
