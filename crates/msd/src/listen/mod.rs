//! Accepting client connections on the instance's socket or pipe.

use msd_protocol::Endpoint;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as imp;
#[cfg(windows)]
use windows as imp;

/// A connected client stream.
pub trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Duplex for T {}

/// A boxed client stream.
pub type Conn = Box<dyn Duplex>;

/// Why binding failed.
#[derive(Debug)]
pub enum BindError {
    /// Another daemon already serves this endpoint.
    AlreadyRunning,
    Io(io::Error),
}

impl From<io::Error> for BindError {
    fn from(e: io::Error) -> Self {
        BindError::Io(e)
    }
}

/// Accepts connections on one endpoint.
pub struct Listener(imp::Inner);

/// Binds `endpoint`, failing with [`BindError::AlreadyRunning`] if a live daemon holds it.
pub async fn bind(endpoint: &Endpoint) -> Result<Listener, BindError> {
    imp::bind(endpoint).await.map(Listener)
}

impl Listener {
    /// Waits for the next client.
    pub async fn accept(&mut self) -> io::Result<Conn> {
        self.0.accept().await
    }
}
