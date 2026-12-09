//! The msctl command line client and its client library.

pub mod attach;
pub mod client;
pub mod daemon_start;

/// The client's version string.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
