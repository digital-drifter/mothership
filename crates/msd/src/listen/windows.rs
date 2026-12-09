use super::{BindError, Conn};
use msd_protocol::Endpoint;
use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsHandle;
use std::ptr::null_mut;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_PIPE_BUSY: i32 = 231;
const SDDL_REVISION_1: u32 = 1;

/// A security descriptor that lets only the current user use the pipe.
struct Descriptor(*mut c_void);

// SAFETY: the descriptor is immutable memory owned by this value until it drops.
unsafe impl Send for Descriptor {}
unsafe impl Sync for Descriptor {}

impl Descriptor {
    fn owner_only() -> io::Result<Descriptor> {
        // Protected DACL with a single allow-all entry for the current user's SID.
        let sddl = format!("D:P(A;;GA;;;{})", msd_protocol::current_user_sid()?);
        let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd: *mut c_void = null_mut();
        // SAFETY: `wide` is NUL terminated and `sd` is a valid out-pointer.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Descriptor(sd))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW, freed once.
        unsafe { LocalFree(self.0) };
    }
}

pub struct Inner {
    name: String,
    descriptor: Descriptor,
    /// The pending instance clients connect to next.
    next: NamedPipeServer,
}

impl Inner {
    fn create_instance(
        name: &str,
        descriptor: &Descriptor,
        first: bool,
    ) -> io::Result<NamedPipeServer> {
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        let mut options = ServerOptions::new();
        options
            .first_pipe_instance(first)
            .reject_remote_clients(true);
        // SAFETY: `attrs` and the descriptor it points to outlive the call.
        unsafe {
            options.create_with_security_attributes_raw(
                name,
                (&mut attrs as *mut SECURITY_ATTRIBUTES).cast(),
            )
        }
    }
}

/// Whether the pipe that already exists is served by the current user.
/// An error means something else holds the name.
async fn existing_pipe_is_ours(name: &str) -> io::Result<()> {
    let squatted = |e: io::Error| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the pipe {name} is held by another user's process: {e}"),
        )
    };
    for _ in 0..200 {
        match ClientOptions::new().open(name) {
            Ok(client) => return msd_protocol::verify_peer(client.as_handle()).map_err(squatted),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            Err(e) => return Err(squatted(e)),
        }
    }
    Err(squatted(io::Error::new(io::ErrorKind::TimedOut, "busy")))
}

pub async fn bind(endpoint: &Endpoint) -> Result<Inner, BindError> {
    let Endpoint::Pipe(name) = endpoint else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a pipe endpoint").into());
    };
    let descriptor = Descriptor::owner_only()?;
    match Inner::create_instance(name, &descriptor, true) {
        Ok(next) => Ok(Inner {
            name: name.clone(),
            descriptor,
            next,
        }),
        Err(e)
            if e.kind() == io::ErrorKind::PermissionDenied
                || e.raw_os_error() == Some(ERROR_ACCESS_DENIED) =>
        {
            // The name exists. Quietly yield only if our own daemon holds it.
            existing_pipe_is_ours(name).await?;
            Err(BindError::AlreadyRunning)
        }
        Err(e) => Err(e.into()),
    }
}

impl Inner {
    pub async fn accept(&mut self) -> io::Result<Conn> {
        if let Err(e) = self.next.connect().await {
            // A client that opened and closed the instance before we got to it leaves it
            // unusable (ERROR_NO_DATA). Waiting on it again would fail the same way for
            // ever, with every new client seeing the pipe busy, so replace it first.
            self.next = Inner::create_instance(&self.name, &self.descriptor, false)?;
            return Err(e);
        }
        // Keep a fresh instance waiting so the next client never sees the pipe missing.
        let fresh = Inner::create_instance(&self.name, &self.descriptor, false)?;
        let connected = std::mem::replace(&mut self.next, fresh);
        Ok(Box::new(connected))
    }
}
