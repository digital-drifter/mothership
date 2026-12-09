//! Starting the app: which daemon instance to use, running `msd` from a per-version copy (so
//! an update never overwrites a binary that is still running), connecting, and ending an old
//! daemon by its pid.

use crate::error::AppError;
use msctl::client::{Client, ConnectOptions, Incoming};
use std::path::{Path, PathBuf};

/// The daemon instance this build talks to. Development builds keep apart from installed ones.
#[cfg(debug_assertions)]
pub const INSTANCE: &str = "app-dev";
#[cfg(not(debug_assertions))]
pub const INSTANCE: &str = "app";

pub fn msd_file_name() -> &'static str {
    if cfg!(windows) { "msd.exe" } else { "msd" }
}

/// Copy the bundled `msd` to `data_dir/msd/<version>/` unless an identical file is there.
pub fn install_msd(bundled: &Path, data_dir: &Path, version: &str) -> Result<PathBuf, AppError> {
    let dir = data_dir.join("msd").join(version);
    let dest = dir.join(msd_file_name());
    if same_contents(bundled, &dest) {
        return Ok(dest);
    }
    std::fs::create_dir_all(&dir)?;
    let temp = dir.join(format!("{}.tmp-{}", msd_file_name(), std::process::id()));
    let result = copy_then_rename(bundled, &temp, &dest);
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result?;
    Ok(dest)
}

/// Whether both files can be read and hold the same bytes.
fn same_contents(a: &Path, b: &Path) -> bool {
    let (Ok(meta_a), Ok(meta_b)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    meta_a.len() == meta_b.len()
        && matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

fn copy_then_rename(from: &Path, temp: &Path, dest: &Path) -> Result<(), AppError> {
    std::fs::copy(from, temp)?;
    #[cfg(target_os = "macos")]
    clear_quarantine(temp);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(temp, std::fs::Permissions::from_mode(0o755))?;
    }
    replace_or_keep(temp, dest)
}

/// Move `temp` over `dest`. If that fails because `dest` is in use (a running `msd.exe` on
/// Windows) and a copy is already there, keep it and drop `temp`.
fn replace_or_keep(temp: &Path, dest: &Path) -> Result<(), AppError> {
    match std::fs::rename(temp, dest) {
        Ok(()) => Ok(()),
        Err(error) if dest.exists() => {
            tracing::warn!(%error, dest = %dest.display(), "keeping the installed msd, it could not be replaced");
            let _ = std::fs::remove_file(temp);
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

/// A copied file inherits `com.apple.quarantine` from a downloaded app, and Gatekeeper may then
/// refuse to run it. Best effort: the attribute is usually absent.
#[cfg(target_os = "macos")]
fn clear_quarantine(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return;
    };
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe { libc::removexattr(path.as_ptr(), c"com.apple.quarantine".as_ptr(), 0) };
}

/// Delete every version folder but `keep_version`. Best effort: on Windows a folder whose
/// `msd.exe` still runs can't be deleted, and that is fine.
pub fn remove_old_msd(data_dir: &Path, keep_version: &str) {
    let Ok(entries) = std::fs::read_dir(data_dir.join("msd")) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name() != keep_version {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Connect to the daemon of `instance`, starting `msd_path` if none runs, and subscribe.
pub async fn connect(instance: &str, msd_path: &Path) -> Result<(Client, Incoming), AppError> {
    let options = ConnectOptions {
        spawn_if_missing: true,
        msd_path: Some(msd_path.to_path_buf()),
        client_name: "mothership-app".into(),
        ..Default::default()
    };
    let (client, incoming) = Client::connect(instance, options).await?;
    client.subscribe().await?;
    Ok((client, incoming))
}

/// End the daemon of `instance` (and with it every session) and wait up to 5 s for it to go.
pub async fn end_daemon(instance: &str) -> Result<(), AppError> {
    let file = msd_protocol::endpoint::pid_file(instance)?;
    let text = std::fs::read_to_string(&file)
        .map_err(|_| AppError::NotFound(format!("no daemon for instance {instance}")))?;
    let pid: u32 = text
        .trim()
        .parse()
        .map_err(|_| AppError::NotFound(format!("unreadable pid file for instance {instance}")))?;
    tokio::task::spawn_blocking(move || terminate(pid))
        .await
        .map_err(|e| AppError::Io(e.to_string()))?
}

/// The file name of the executable of a unix process, if it can be found.
#[cfg(unix)]
fn exe_file_name(pid: u32) -> Option<String> {
    #[cfg(target_os = "macos")]
    let path = {
        use std::os::unix::ffi::OsStrExt;
        let mut buffer = vec![0u8; 4096];
        // SAFETY: the buffer is valid for the length given.
        let n = unsafe {
            libc::proc_pidpath(
                pid as libc::c_int,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
            )
        };
        if n <= 0 {
            return None;
        }
        buffer.truncate(n as usize);
        PathBuf::from(std::ffi::OsStr::from_bytes(&buffer))
    };
    #[cfg(not(target_os = "macos"))]
    let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    Some(path.file_name()?.to_string_lossy().into_owned())
}

fn not_msd(pid: u32) -> AppError {
    AppError::NotFound(format!("process {pid} is not {}", msd_file_name()))
}

#[cfg(unix)]
fn terminate(pid: u32) -> Result<(), AppError> {
    use std::time::{Duration, Instant};
    // A stale pid file may name a process the OS has since given to something else.
    if exe_file_name(pid).as_deref() != Some(msd_file_name()) {
        return Err(not_msd(pid));
    }
    let pid = pid as libc::pid_t;
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        let error = std::io::Error::last_os_error();
        return Err(match error.raw_os_error() {
            Some(libc::ESRCH) => AppError::NotFound(format!("no process {pid}")),
            _ => error.into(),
        });
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while unsafe { libc::kill(pid, 0) } == 0 {
        if Instant::now() > deadline {
            return Err(AppError::Daemon(format!("process {pid} did not exit")));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

#[cfg(windows)]
fn terminate(pid: u32) -> Result<(), AppError> {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    };
    // SAFETY: plain Win32 calls; the handle is closed on every path.
    unsafe {
        let handle = OpenProcess(
            PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        );
        if handle.is_null() {
            return Err(AppError::NotFound(format!("no process {pid}")));
        }
        // A stale pid file may name a process the OS has since given to something else.
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let is_msd = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) != 0
            && String::from_utf16_lossy(&buffer[..len as usize])
                .rsplit(['\\', '/'])
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(msd_file_name()));
        if !is_msd {
            CloseHandle(handle);
            return Err(not_msd(pid));
        }
        let result = if TerminateProcess(handle, 1) == 0 {
            Err(std::io::Error::last_os_error().into())
        } else if WaitForSingleObject(handle, 5000) == WAIT_OBJECT_0 {
            Ok(())
        } else {
            Err(AppError::Daemon(format!("process {pid} did not exit")))
        };
        CloseHandle(handle);
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn install_copies_once_and_is_executable() {
        let tmp = tempfile::tempdir().unwrap();
        let bundled = tmp.path().join("bundled-msd");
        std::fs::write(&bundled, b"binary bytes").unwrap();
        let data = tmp.path().join("data");
        let first = install_msd(&bundled, &data, "0.2.0").unwrap();
        assert_eq!(first, data.join("msd").join("0.2.0").join(msd_file_name()));
        assert_eq!(std::fs::read(&first).unwrap(), b"binary bytes");
        let modified = std::fs::metadata(&first).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let second = install_msd(&bundled, &data, "0.2.0").unwrap();
        assert_eq!(first, second);
        assert_eq!(
            std::fs::metadata(&second).unwrap().modified().unwrap(),
            modified
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&second).unwrap().permissions().mode();
            assert!(mode & 0o111 != 0);
        }
        // No temp file is left behind.
        assert_eq!(
            std::fs::read_dir(first.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn install_replaces_a_same_size_file_with_other_contents() {
        let tmp = tempfile::tempdir().unwrap();
        let bundled = tmp.path().join("bundled-msd");
        std::fs::write(&bundled, b"build A").unwrap();
        let data = tmp.path().join("data");
        let dest = install_msd(&bundled, &data, "0.2.0").unwrap();
        std::fs::write(&bundled, b"build B").unwrap();
        install_msd(&bundled, &data, "0.2.0").unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"build B");
    }

    #[test]
    fn replace_keeps_an_existing_destination_when_the_rename_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let temp = tmp.path().join("msd.tmp");
        std::fs::write(&temp, b"new").unwrap();
        // A directory can't be renamed over by a file, standing in for a running msd.exe.
        let dest = tmp.path().join("msd");
        std::fs::create_dir(&dest).unwrap();
        replace_or_keep(&temp, &dest).unwrap();
        assert!(dest.is_dir());
        assert!(!temp.exists());
    }

    #[test]
    fn replace_fails_when_the_rename_fails_and_nothing_is_there() {
        let tmp = tempfile::tempdir().unwrap();
        let result = replace_or_keep(&tmp.path().join("missing"), &tmp.path().join("msd"));
        assert!(result.is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn install_clears_the_quarantine_attribute() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempfile::tempdir().unwrap();
        let bundled = tmp.path().join("bundled-msd");
        std::fs::write(&bundled, b"binary bytes").unwrap();
        let path = std::ffi::CString::new(bundled.as_os_str().as_bytes()).unwrap();
        let value = b"0081;00000000;test;";
        let set = unsafe {
            libc::setxattr(
                path.as_ptr(),
                c"com.apple.quarantine".as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
                0,
            )
        };
        assert_eq!(set, 0, "could not set the attribute");
        let dest = install_msd(&bundled, &tmp.path().join("data"), "0.2.0").unwrap();
        let dest = std::ffi::CString::new(dest.as_os_str().as_bytes()).unwrap();
        let read = unsafe {
            libc::getxattr(
                dest.as_ptr(),
                c"com.apple.quarantine".as_ptr(),
                std::ptr::null_mut(),
                0,
                0,
                0,
            )
        };
        assert_eq!(read, -1);
    }

    #[test]
    fn remove_old_keeps_current() {
        let tmp = tempfile::tempdir().unwrap();
        for v in ["0.1.0", "0.2.0"] {
            let dir = tmp.path().join("msd").join(v);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(msd_file_name()), b"x").unwrap();
        }
        remove_old_msd(tmp.path(), "0.2.0");
        let left: Vec<_> = std::fs::read_dir(tmp.path().join("msd"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, vec!["0.2.0".to_string()]);
    }

    #[tokio::test]
    async fn end_daemon_refuses_a_pid_that_is_not_msd() {
        let instance = format!("core-stale-{}", std::process::id());
        let file = msd_protocol::endpoint::pid_file(&instance).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, format!("{}\n", std::process::id())).unwrap();
        let result = end_daemon(&instance).await;
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(file.parent().unwrap());
        assert!(matches!(result, Err(AppError::NotFound(_))), "{result:?}");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn instance_by_build() {
        assert_eq!(INSTANCE, "app-dev");
    }
}
