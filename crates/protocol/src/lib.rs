pub mod control;
pub mod file;
pub mod signaling;

pub use control::*;
pub use file::*;
pub use signaling::*;

/// Protocol version checked during signaling handshake.
pub const PROTOCOL_VERSION: u32 = 1;

/// WebRTC DataChannel labels shared by Host and Client.
pub const DC_INPUT_FAST: &str = "input-fast";
pub const DC_CONTROL_RELIABLE: &str = "control-reliable";
pub const DC_FILE_TRANSFER: &str = "file-transfer";
