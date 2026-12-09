use super::{BindError, Conn};
use msd_protocol::Endpoint;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use tokio::net::{UnixListener, UnixStream};

pub struct Inner {
    listener: UnixListener,
    path: PathBuf,
    /// Held for as long as this daemon lives; it is what keeps a second daemon out.
    _lock: File,
}

/// Creates `dir` with mode 0700 if it is missing, then refuses it unless it is ours and private.
fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    msd_protocol::verify_socket_dir_at(dir)
}

/// Takes the instance's lock, or `None` if another daemon holds it.
fn take_lock(path: &Path) -> io::Result<Option<File>> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path.with_extension("lock"))?;
    // SAFETY: the descriptor is valid for the duration of the call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(file));
    }
    let err = io::Error::last_os_error();
    if err.kind() == io::ErrorKind::WouldBlock {
        Ok(None)
    } else {
        Err(err)
    }
}

pub async fn bind(endpoint: &Endpoint) -> Result<Inner, BindError> {
    let Endpoint::Unix(path) = endpoint else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a unix endpoint").into());
    };
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "socket path has no folder"))?;
    ensure_private_dir(dir)?;
    let Some(lock) = take_lock(path)? else {
        return Err(BindError::AlreadyRunning);
    };
    if path.symlink_metadata().is_ok() {
        if UnixStream::connect(path).await.is_ok() {
            return Err(BindError::AlreadyRunning);
        }
        // Nobody answers: a crashed daemon left this behind.
        std::fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    // The folder is already private; this keeps the socket private if it is ever moved.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(Inner {
        listener,
        path: path.clone(),
        _lock: lock,
    })
}

impl Inner {
    pub async fn accept(&mut self) -> io::Result<Conn> {
        let (stream, _) = self.listener.accept().await?;
        Ok(Box::new(stream))
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
