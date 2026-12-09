//! Daemon settings.

use std::time::Duration;

/// How one daemon instance behaves.
#[derive(Debug, Clone)]
pub struct Config {
    /// The instance name; it picks the socket and state folder.
    pub instance: String,
    /// Lines of scrollback kept for each session.
    pub scrollback_lines: usize,
    /// How long the daemon stays up with no sessions and no clients.
    pub idle_exit: Duration,
    /// Live output bytes queued for one connection before it counts as too slow.
    pub outbox_limit: usize,
}

impl Config {
    /// The defaults for `instance`.
    pub fn new(instance: impl Into<String>) -> Self {
        Config {
            instance: instance.into(),
            scrollback_lines: 10_000,
            idle_exit: Duration::from_secs(30),
            outbox_limit: 4 * 1024 * 1024,
        }
    }
}
