use msctl::client::ClientError;
use serde::{Serialize, Serializer};
use std::fmt;

/// Errors the app reports to its UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppError {
    Io(String),
    Config(String),
    Daemon(String),
    Disconnected,
    VersionMismatch { daemon: u32 },
    NotFound(String),
    Invalid(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Io(m) => write!(f, "i/o error: {m}"),
            AppError::Config(m) => write!(f, "settings error: {m}"),
            AppError::Daemon(m) => write!(f, "{m}"),
            AppError::Disconnected => write!(f, "the session daemon is not connected"),
            AppError::VersionMismatch { daemon } => {
                write!(f, "the session daemon speaks protocol {daemon}")
            }
            AppError::NotFound(m) => write!(f, "not found: {m}"),
            AppError::Invalid(m) => write!(f, "invalid: {m}"),
        }
    }
}

impl std::error::Error for AppError {}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        AppError::Io(error.to_string())
    }
}

impl From<ClientError> for AppError {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::NotRunning | ClientError::Closed => AppError::Disconnected,
            ClientError::VersionMismatch { daemon } => AppError::VersionMismatch { daemon },
            // The message stays intact: callers match on its text (e.g. "unknown op").
            ClientError::Daemon(body) => AppError::Daemon(body.message),
            ClientError::Io(e) => AppError::Io(e.to_string()),
            ClientError::Protocol(m) => AppError::Daemon(m),
            other => AppError::Daemon(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_maps_to_disconnected() {
        assert_eq!(AppError::from(ClientError::Closed), AppError::Disconnected);
        assert_eq!(
            AppError::from(ClientError::VersionMismatch { daemon: 9 }),
            AppError::VersionMismatch { daemon: 9 }
        );
    }

    #[test]
    fn serializes_as_display_string() {
        let json = serde_json::to_string(&AppError::NotFound("x".into())).unwrap();
        assert_eq!(json, "\"not found: x\"");
    }
}
