//! Platform-independent core of Lobbit.
//!
//! Every layer is a trait (see [`traits`]). The [`Node`] only talks to those traits, so each
//! device assembles its own implementations at startup, and tests use the in-memory ones in
//! [`fakes`].
//!
//! All received content goes through [`ReceivePolicy`]; there is no other path that lands it.

pub mod error;
pub mod fakes;
pub mod node;
pub mod policy;
pub mod short_code;
pub mod traits;
pub mod types;

pub use error::{Error, Result};
pub use node::{Node, Parts};
pub use policy::DefaultPolicy;
pub use traits::{
    Discovery, History, Inbox, Outbox, Pasteboard, Peer, PeerRegistry, PendingStore, Presenter,
    ReceivePolicy,
};
pub use types::*;
