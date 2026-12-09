//! Where the daemon's socket (or pipe) and state folder live for each user and instance.
//!
//! The daemon and every client call into this module so they agree on the names.

use crate::validate::validate_name;
use std::io;
use std::path::PathBuf;

/// How a client reaches the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A Unix domain socket path.
    Unix(PathBuf),
    /// A Windows named pipe, like `\\.\pipe\mothership-msd-<SID>-<instance>`.
    Pipe(String),
}

fn check_instance(instance: &str) -> io::Result<()> {
    validate_name(instance).map_err(|m| io::Error::new(io::ErrorKind::InvalidInput, m))
}

#[cfg(unix)]
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// An XDG base directory value, or `None` if unset, empty or relative (the spec says to ignore those).
#[cfg(unix)]
fn xdg_dir(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|p| p.is_absolute())
}

#[cfg(unix)]
fn env_xdg(name: &str) -> Option<PathBuf> {
    xdg_dir(std::env::var_os(name))
}

/// The longest socket path that fits `sun_path` on macOS (104 bytes with the terminator).
#[cfg(unix)]
const MAX_SOCKET_PATH: usize = 103;

/// The folder (not created here) that holds sockets, given the relevant environment.
#[cfg(unix)]
fn unix_socket_folder(
    xdg_runtime_dir: Option<PathBuf>,
    tmpdir: Option<PathBuf>,
    uid: u32,
) -> PathBuf {
    if cfg!(target_os = "macos") {
        // $TMPDIR keeps the path under the 104-byte sun_path limit.
        tmpdir
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join(format!("msd-{uid}"))
    } else {
        match xdg_runtime_dir {
            Some(dir) => dir.join("msd"),
            None => PathBuf::from(format!("/tmp/msd-{uid}")),
        }
    }
}

#[cfg(unix)]
fn unix_socket_path(
    xdg_runtime_dir: Option<PathBuf>,
    tmpdir: Option<PathBuf>,
    uid: u32,
    instance: &str,
) -> PathBuf {
    unix_socket_folder(xdg_runtime_dir, tmpdir, uid).join(format!("{instance}.sock"))
}

/// The 0700 folder that holds sockets. The caller creates it and checks its ownership.
#[cfg(unix)]
pub fn socket_dir() -> io::Result<PathBuf> {
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    Ok(unix_socket_folder(
        env_xdg("XDG_RUNTIME_DIR"),
        env_path("TMPDIR"),
        uid,
    ))
}

/// The endpoint for an instance, after validating its name.
pub fn endpoint(instance: &str) -> io::Result<Endpoint> {
    check_instance(instance)?;
    #[cfg(unix)]
    {
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        let path = unix_socket_path(
            env_xdg("XDG_RUNTIME_DIR"),
            env_path("TMPDIR"),
            uid,
            instance,
        );
        if path.as_os_str().len() > MAX_SOCKET_PATH {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "socket path is longer than {MAX_SOCKET_PATH} bytes: {}",
                    path.display()
                ),
            ));
        }
        Ok(Endpoint::Unix(path))
    }
    #[cfg(windows)]
    {
        Ok(Endpoint::Pipe(format!(
            r"\\.\pipe\mothership-msd-{}-{instance}",
            current_user_sid()?
        )))
    }
}

/// The file where a running daemon records its process id. Not created here.
pub fn pid_file(instance: &str) -> io::Result<PathBuf> {
    Ok(state_dir(instance)?.join("msd.pid"))
}

/// The folder for an instance's logs. Not created here.
pub fn state_dir(instance: &str) -> io::Result<PathBuf> {
    check_instance(instance)?;
    let missing = |var: &str| io::Error::new(io::ErrorKind::NotFound, format!("{var} is not set"));
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").ok_or_else(|| missing("HOME"))?;
        Ok(PathBuf::from(home)
            .join("Library/Application Support/Mothership/msd")
            .join(instance))
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA").ok_or_else(|| missing("LOCALAPPDATA"))?;
        Ok(PathBuf::from(base).join(r"Mothership\msd").join(instance))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = match env_xdg("XDG_STATE_HOME") {
            Some(dir) => dir,
            None => PathBuf::from(std::env::var_os("HOME").ok_or_else(|| missing("HOME"))?)
                .join(".local/state"),
        };
        Ok(base.join("mothership/msd").join(instance))
    }
}

/// The current user's SID as a string, like `S-1-5-21-...`.
#[cfg(windows)]
pub fn current_user_sid() -> io::Result<String> {
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: GetCurrentProcess returns a pseudo handle that needs no cleanup.
    process_user_sid(unsafe { GetCurrentProcess() })
}

/// The SID string of the user a process runs as. `process` needs query access.
#[cfg(windows)]
pub(crate) fn process_user_sid(
    process: windows_sys::Win32::Foundation::HANDLE,
) -> io::Result<String> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::OpenProcessToken;

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful OpenProcessToken and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    // SAFETY: plain Win32 calls with correctly sized, live buffers; every handle and the
    // string allocated by ConvertSidToStringSidW is released before returning.
    unsafe {
        let mut raw: HANDLE = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut raw) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Handle(raw);

        let mut len = 0u32;
        GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut len);
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        // u64 elements keep the buffer aligned for TOKEN_USER.
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) == 0 {
            return Err(io::Error::last_os_error());
        }
        let user = &*(buf.as_ptr().cast::<TOKEN_USER>());

        let mut wide: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut wide) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut n = 0;
        while *wide.add(n) != 0 {
            n += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(wide, n));
        LocalFree(wide.cast());
        Ok(sid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_rejects_bad_instance() {
        let err = endpoint("a b").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn endpoint_is_socket_in_uid_folder() {
        let Endpoint::Unix(p) = endpoint("default").unwrap() else {
            panic!("expected a unix endpoint");
        };
        let uid = unsafe { libc::getuid() };
        assert!(p.ends_with(format!("msd-{uid}/default.sock")), "{p:?}");
        assert!(p.as_os_str().len() <= 103, "{p:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn endpoint_is_socket_in_runtime_folder() {
        let dir = tempfile::tempdir().unwrap();
        let p = unix_socket_path(Some(dir.path().into()), None, 1000, "default");
        assert_eq!(p, dir.path().join("msd/default.sock"));
        let p = unix_socket_path(None, None, 1000, "default");
        assert_eq!(p, std::path::PathBuf::from("/tmp/msd-1000/default.sock"));
        let Endpoint::Unix(p) = endpoint("default").unwrap() else {
            panic!("expected a unix endpoint");
        };
        assert!(p.as_os_str().len() <= 103, "{p:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_socket_falls_back_to_tmp() {
        let p = unix_socket_path(None, None, 501, "x");
        assert_eq!(p, std::path::PathBuf::from("/tmp/msd-501/x.sock"));
        let p = unix_socket_path(None, Some("/var/T/".into()), 501, "x");
        assert_eq!(p, std::path::PathBuf::from("/var/T/msd-501/x.sock"));
    }

    #[cfg(windows)]
    #[test]
    fn endpoint_is_pipe_with_sid() {
        let Endpoint::Pipe(name) = endpoint("default").unwrap() else {
            panic!("expected a pipe endpoint");
        };
        let rest = name
            .strip_prefix(r"\\.\pipe\mothership-msd-S-1-5-")
            .expect(&name);
        let ids = rest.strip_suffix("-default").expect(&name);
        assert!(!ids.is_empty() && ids.chars().all(|c| c.is_ascii_digit() || c == '-'));
    }

    #[cfg(unix)]
    #[test]
    fn endpoint_rejects_socket_path_too_long_for_sun_path() {
        let long = "a".repeat(128);
        let err = endpoint(&long).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains(&long), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn relative_xdg_values_are_ignored() {
        use std::ffi::OsString;
        assert_eq!(xdg_dir(Some(OsString::from("run/user"))), None);
        assert_eq!(xdg_dir(Some(OsString::from(""))), None);
        assert_eq!(xdg_dir(None), None);
        assert_eq!(
            xdg_dir(Some(OsString::from("/run/user/1"))),
            Some(PathBuf::from("/run/user/1"))
        );
    }

    #[test]
    fn state_dir_ends_with_instance() {
        let d = state_dir("default").unwrap();
        assert_eq!(d.file_name().unwrap(), "default");
        assert_eq!(d.parent().unwrap().file_name().unwrap(), "msd");
        assert_eq!(
            state_dir("a/b").unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
}
