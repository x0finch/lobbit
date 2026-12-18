//! File-backed implementations of the storage layers.
//!
//! - [`FsInbox`]: moves landed files into the inbox folder and quarantines them on request.
//! - [`FsPending`]: content from untrusted peers; files stay in a private staging folder.
//! - [`FileHistory`], [`FileRegistry`], [`FileOutbox`]: small encrypted JSON files.
//!
//! The encryption key is created by the shell and kept in the Keychain.

mod encrypted;
mod history;
mod inbox;
mod outbox;
mod pending;
mod registry;

pub use encrypted::{generate_key, EncryptedJson, Key};
pub use history::FileHistory;
pub use inbox::{sanitize_relative_path, FsInbox};
pub use outbox::FileOutbox;
pub use pending::FsPending;
pub use registry::FileRegistry;
