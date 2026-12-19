//! Networking for Lobbit: LocalSend protocol v2 over mutual TLS, LAN multicast discovery,
//! manually added addresses, and the [`Runtime`] that drives a node.

pub mod client;
pub mod dto;
pub mod identity;
pub mod peer;
pub mod runtime;
pub mod server;
pub mod tls;

pub use identity::Identity;
pub use runtime::{Config, DiscoveryStatus, Runtime, Shell};
