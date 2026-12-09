//! Checks that an endpoint belongs to the current user, so a client never talks to a
//! socket or pipe that another user created first (endpoint squatting).

use std::io;

fn denied(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

/// Checks that `dir` is a real folder (not a symlink), owned by the current user, with no
/// group or other access. A missing folder is reported as `NotFound`.
#[cfg(unix)]
pub fn verify_socket_dir_at(dir: &std::path::Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(dir)?;
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    if !meta.file_type().is_dir() {
        return Err(denied(format!(
            "{} is not a plain folder (it may be a symlink)",
            dir.display()
        )));
    }
    if meta.uid() != uid {
        return Err(denied(format!(
            "{} is owned by another user (uid {})",
            dir.display(),
            meta.uid()
        )));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(denied(format!(
            "{} is accessible by other users (mode {:o})",
            dir.display(),
            meta.mode() & 0o7777
        )));
    }
    Ok(())
}

/// [`verify_socket_dir_at`] for this user's socket folder.
#[cfg(unix)]
pub fn verify_socket_dir() -> io::Result<()> {
    verify_socket_dir_at(&crate::endpoint::socket_dir()?)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(fd: std::os::fd::BorrowedFd<'_>) -> io::Result<u32> {
    use std::os::fd::AsRawFd;
    // SAFETY: ucred is plain data; getsockopt writes at most `len` bytes into it.
    unsafe {
        let mut cred: libc::ucred = std::mem::zeroed();
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let rc = libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        );
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(cred.uid)
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn peer_uid(fd: std::os::fd::BorrowedFd<'_>) -> io::Result<u32> {
    use std::os::fd::AsRawFd;
    let (mut uid, mut gid) = (0 as libc::uid_t, 0 as libc::gid_t);
    // SAFETY: both out-pointers are valid for the call.
    if unsafe { libc::getpeereid(fd.as_raw_fd(), &mut uid, &mut gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(uid)
}

/// Checks that the process on the other end of a connected socket runs as the current user.
#[cfg(unix)]
pub fn verify_peer(fd: std::os::fd::BorrowedFd<'_>) -> io::Result<()> {
    let peer = peer_uid(fd)?;
    // SAFETY: getuid has no preconditions and cannot fail.
    let me = unsafe { libc::getuid() };
    if peer != me {
        return Err(denied(format!(
            "the peer runs as uid {peer}, not the current user (uid {me})"
        )));
    }
    Ok(())
}

/// Checks that the process serving a connected pipe client handle runs as the current user.
#[cfg(windows)]
pub fn verify_peer(handle: std::os::windows::io::BorrowedHandle<'_>) -> io::Result<()> {
    use crate::endpoint::{current_user_sid, process_user_sid};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let mut pid = 0u32;
    // SAFETY: the handle is a live pipe handle and `pid` is a valid out-pointer.
    if unsafe { GetNamedPipeServerProcessId(handle.as_raw_handle() as HANDLE, &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: plain Win32 call; a null result means failure.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    let sid = process_user_sid(process);
    // SAFETY: `process` came from a successful OpenProcess and is closed once.
    unsafe { CloseHandle(process) };
    let sid = sid?;
    let me = current_user_sid()?;
    if sid != me {
        return Err(denied(format!(
            "the pipe's server runs as {sid}, not the current user ({me})"
        )));
    }
    Ok(())
}
