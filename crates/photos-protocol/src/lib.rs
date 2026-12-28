//! Encoding and decoding of the unofficial Google Photos mobile protocol.
//!
//! Every endpoint and field number here was observed in the MIT-licensed
//! projects listed in `docs/PROVENANCE.md`. Nothing is guessed: what those
//! projects do not document is reported as unsupported or unknown.

/// Raised whenever messages change in a way that can alter how the server
/// treats uploads. Earlier trial results stop counting.
pub const PROTOCOL_REVISION: u32 = 1;

pub mod endpoints;
pub mod library;
pub mod mask;
pub mod messages;
pub mod wire;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    #[error("malformed message: {0}")]
    Malformed(&'static str),
    #[error("field {field} has an unexpected type")]
    UnexpectedType { field: u32 },
    #[error("response is missing {0}")]
    Missing(&'static str),
    #[error("unsupported {0}")]
    Unsupported(&'static str),
}

pub type Result<T> = std::result::Result<T, ProtocolError>;
