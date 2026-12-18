use crate::types::RejectReason;

/// Errors returned by the core and by layer implementations.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The peer or layer does not support this operation, e.g. a short code on a LocalSend peer.
    #[error("operation not supported")]
    Unsupported,
    /// No peer with this fingerprint is known.
    #[error("unknown peer")]
    UnknownPeer,
    /// The peer is known but not reachable right now.
    #[error("peer is offline")]
    Offline,
    /// The receiving side refused the item.
    #[error("rejected: {0:?}")]
    Rejected(RejectReason),
    /// No pending item with this id.
    #[error("pending item not found")]
    NotFound,
    /// The peer answered, but not in a way we understand.
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
