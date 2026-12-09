//! Starting the daemon as a detached process that outlives the program that started it.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The `msd` binary to start: `MSD_PATH`, else the `msd` next to this program.
pub fn default_msd_path() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os("MSD_PATH").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "no folder for the current program")
    })?;
    Ok(dir.join(format!("msd{}", std::env::consts::EXE_SUFFIX)))
}

fn command(msd_path: &Path, instance: &str, idle_exit_secs: Option<u64>) -> Command {
    let mut cmd = Command::new(msd_path);
    cmd.args(["--instance", instance]);
    if let Some(secs) = idle_exit_secs {
        cmd.args(["--idle-exit-secs", &secs.to_string()]);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

/// Starts `msd` for `instance`, detached from this program's terminal and process group.
/// Returns once the process has started, not once it listens.
pub fn spawn_daemon(
    msd_path: &Path,
    instance: &str,
    idle_exit_secs: Option<u64>,
) -> io::Result<()> {
    let mut cmd = command(msd_path, instance, idle_exit_secs);
    #[cfg(unix)]
    let child = {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe and the closure touches nothing else.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        cmd.spawn()?
    };
    #[cfg(windows)]
    let child = {
        use std::os::windows::process::CommandExt;
        // The daemon would otherwise inherit our standard handles (CreateProcess inherits every
        // inheritable handle) and hold a caller's pipe open for its whole life, so a script
        // reading our output would never see end-of-file.
        let _not_inherited = NotInherited::std_handles();
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        const ERROR_ACCESS_DENIED: i32 = 5;
        let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
        match cmd.creation_flags(base | CREATE_BREAKAWAY_FROM_JOB).spawn() {
            Ok(child) => child,
            // A job that forbids breakaway refuses the flag; stay in the job rather than fail.
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) => {
                eprintln!(
                    "warning: could not break away from the parent job ({e}); starting msd inside it"
                );
                let mut cmd = command(msd_path, instance, idle_exit_secs);
                cmd.creation_flags(base).spawn()?
            }
            Err(e) => return Err(e),
        }
    };
    // Reap the child when it exits, so a long-lived caller doesn't keep a zombie.
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
    Ok(())
}

/// Marks the standard handles non-inheritable until dropped.
#[cfg(windows)]
struct NotInherited(Vec<(windows_sys::Win32::Foundation::HANDLE, u32)>);

#[cfg(windows)]
impl NotInherited {
    fn std_handles() -> NotInherited {
        use windows_sys::Win32::Foundation::{
            GetHandleInformation, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
        };
        use windows_sys::Win32::System::Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        };
        let mut changed = Vec::new();
        for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: plain handle queries on our own standard handles; failures are skipped.
            unsafe {
                let handle = GetStdHandle(which);
                if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                    continue;
                }
                let mut flags = 0;
                if GetHandleInformation(handle, &mut flags) != 0
                    && flags & HANDLE_FLAG_INHERIT != 0
                    && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) != 0
                {
                    changed.push((handle, flags));
                }
            }
        }
        NotInherited(changed)
    }
}

#[cfg(windows)]
impl Drop for NotInherited {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
        for (handle, _) in &self.0 {
            // SAFETY: restores the flag this guard cleared on a handle that is still open.
            unsafe {
                SetHandleInformation(*handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            }
        }
    }
}
