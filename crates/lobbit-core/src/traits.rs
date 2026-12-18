//! The layer interfaces. The core only depends on these.

use std::path::PathBuf;

use async_trait::async_trait;
use futures::stream::BoxStream;

use crate::{error::Result, types::*};

/// Discovery: how peers are found.
pub trait Discovery: Send + Sync {
    /// Stream of peers as they are seen. Implementations may repeat an announcement.
    fn announcements(&self) -> BoxStream<'static, PeerAnnouncement>;
}

/// A remote peer: how to transfer and what it can receive.
#[async_trait]
pub trait Peer: Send + Sync {
    fn fingerprint(&self) -> Fingerprint;
    fn capabilities(&self) -> Capabilities;
    async fn send(&self, item: OutgoingItem) -> Result<Delivered>;
    /// Ask the peer to show the short code for this pair while trust is being confirmed.
    /// Returns [`crate::Error::Unsupported`] when the peer cannot show one.
    async fn show_short_code(&self, code: ShortCode) -> Result<()>;
}

/// Policy: what to do with an incoming item. The only place that decides.
pub trait ReceivePolicy: Send + Sync {
    /// `sender` is `None` when the peer is unknown; it is treated as untrusted.
    fn decide(
        &self,
        item: &IncomingItem,
        sender: Option<&PeerRecord>,
        pending: PendingStats,
    ) -> Decision;
}

/// Storage: where landed files go.
pub trait Inbox: Send + Sync {
    /// Move a staged file into the inbox folder and return its final path. `quarantine` marks
    /// the file so the OS checks it on first open.
    fn land(&self, file: FileContent, quarantine: bool) -> Result<PathBuf>;
}

/// Storage: content from untrusted peers waiting for the user.
pub trait PendingStore: Send + Sync {
    fn hold(&self, item: IncomingItem) -> Result<ItemId>;
    fn release(&self, id: ItemId) -> Option<IncomingItem>;
    /// Drop everything from one sender, e.g. when it is blocked.
    fn discard_from(&self, sender: &Fingerprint);
    fn stats(&self, sender: &Fingerprint) -> PendingStats;
    fn list(&self) -> Vec<PendingView>;
}

/// Storage: file area and clipboard history.
pub trait History: Send + Sync {
    fn record(&self, entry: HistoryEntry) -> Result<()>;
    /// Newest first.
    fn recent(&self, limit: usize) -> Vec<HistoryEntry>;
}

/// Storage: known peers and their trust levels.
pub trait PeerRegistry: Send + Sync {
    fn get(&self, fingerprint: &Fingerprint) -> Option<PeerRecord>;
    fn put(&self, record: PeerRecord) -> Result<()>;
    fn all(&self) -> Vec<PeerRecord>;
}

/// Shell bridge: the system pasteboard.
pub trait Pasteboard: Send + Sync {
    fn write_text(&self, text: &str) -> Result<()>;
}

/// Presentation: where it is shown. Implemented by the native shell.
pub trait Presenter: Send + Sync {
    fn render(&self, state: IslandState);
    /// Show the short code on this device because a peer is confirming trust with us.
    fn show_short_code(&self, peer: Fingerprint, code: ShortCode);
}
