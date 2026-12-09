//! The msd session daemon.

pub mod config;
pub mod listen;
pub mod outbox;
pub mod seed;
pub mod server;
pub mod session;
pub mod spawn;
pub mod terminal;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

/// The daemon's version string.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
