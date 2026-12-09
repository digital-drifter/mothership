//! Wire protocol shared by the msd daemon and its clients.

pub mod access;
pub mod endpoint;
pub mod frame;
pub mod message;
pub mod validate;

pub use access::verify_peer;
#[cfg(unix)]
pub use access::{verify_socket_dir, verify_socket_dir_at};
#[cfg(windows)]
pub use endpoint::current_user_sid;
#[cfg(unix)]
pub use endpoint::socket_dir;
pub use endpoint::{Endpoint, endpoint, state_dir};
pub use frame::{Frame, FrameDecoder, FrameError, MAX_FRAME, PROTOCOL_VERSION, encode};
pub use message::*;
