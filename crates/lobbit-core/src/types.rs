//! Plain data types shared by all layers.

use std::{fmt, net::SocketAddr, ops::BitOr, path::PathBuf, time::SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// SHA-256 of a device's TLS certificate. Trust is bound to this, never to the device name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fingerprint(pub [u8; 32]);

impl Fingerprint {
    /// Fingerprint of a DER-encoded certificate.
    pub fn of_certificate(der: &[u8]) -> Self {
        Self(Sha256::digest(der).into())
    }

    /// Lowercase hex of all 32 bytes.
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// First four hex characters, uppercase. Shown after the name when two devices share a name.
    pub fn short(&self) -> String {
        self.to_hex()[..4].to_uppercase()
    }
}

impl Fingerprint {
    /// Parse the output of [`Fingerprint::to_hex`].
    /// Accepts upper and lower case.
    pub fn from_hex(s: &str) -> Option<Self> {
        if s.len() != 64 || !s.is_ascii() {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Self(out))
    }
}

impl Serialize for Fingerprint {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Fingerprint {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Fingerprint::from_hex(&s).ok_or_else(|| serde::de::Error::custom("invalid fingerprint"))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fingerprint({})", &self.to_hex()[..16])
    }
}

/// Trust level that this device assigns to a peer. Set unilaterally; the peer may assign a
/// different level to us.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trust {
    #[default]
    Untrusted,
    Trusted,
    Blocked,
}

/// What kind of software runs on the peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PeerKind {
    /// Lobbit on a Mac.
    Native,
    /// LocalSend on any platform.
    LocalSend,
}

/// How the peer was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Via {
    /// LAN multicast discovery.
    Lan,
    /// Address added by hand, e.g. over Tailscale.
    Manual,
}

/// What a peer can do. The UI asks this instead of checking the peer kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities(u8);

impl Capabilities {
    pub const NONE: Self = Self(0);
    pub const FILES: Self = Self(1);
    pub const TEXT: Self = Self(1 << 1);
    pub const CLIPBOARD_SYNC: Self = Self(1 << 2);
    pub const SHORT_CODE: Self = Self(1 << 3);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Capabilities {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// A peer seen by a [`crate::Discovery`] implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerAnnouncement {
    pub fingerprint: Fingerprint,
    pub alias: String,
    pub kind: PeerKind,
    pub address: SocketAddr,
    pub via: Via,
}

/// What this device remembers about a peer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRecord {
    pub fingerprint: Fingerprint,
    pub alias: String,
    pub kind: PeerKind,
    pub trust: Trust,
    /// Send every local copy to this peer. Trusted native peers only.
    pub auto_send: bool,
    /// Write this peer's synced copies to the system pasteboard. Trusted native peers only.
    pub auto_receive: bool,
    /// The user has dealt with this peer: added its address, trusted it or accepted its content.
    pub added: bool,
}

impl PeerRecord {
    pub fn new(fingerprint: Fingerprint, alias: impl Into<String>, kind: PeerKind) -> Self {
        Self {
            fingerprint,
            alias: alias.into(),
            kind,
            trust: Trust::Untrusted,
            auto_send: false,
            auto_receive: false,
            added: false,
        }
    }

    /// Whether the clipboard auto-sync switches may be turned on.
    pub fn can_auto_sync(&self) -> bool {
        self.trust == Trust::Trusted && self.kind == PeerKind::Native
    }
}

/// A file staged on local disk, either by the transport (incoming) or by the user (outgoing).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContent {
    pub name: String,
    pub size: u64,
    pub path: PathBuf,
}

/// What is being transferred.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Content {
    File(FileContent),
    Text(String),
}

impl Content {
    /// Short human-readable label, used in logs and the pending list.
    pub fn label(&self) -> &str {
        match self {
            Content::File(f) => &f.name,
            Content::Text(t) => t,
        }
    }
}

/// Why the content was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The user dragged, pasted or picked it.
    Manual,
    /// Clipboard auto-sync.
    AutoSync,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingItem {
    pub sender: Fingerprint,
    pub content: Content,
    pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutgoingItem {
    pub content: Content,
    pub origin: Origin,
}

/// Acknowledgement that the peer received the item. It says nothing about where it landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delivered;

/// Four-digit code shown on both screens while confirming trust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortCode(pub u16);

impl fmt::Display for ShortCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}", self.0)
    }
}

/// Identifier of an item in the pending store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(pub u64);

/// Outcome of [`crate::ReceivePolicy::decide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Land it now: files into the inbox, text onto the system pasteboard.
    Land,
    /// Keep it in Pending until the user accepts or discards it.
    Hold,
    /// Record synced text in the history only; leave the system pasteboard alone.
    RecordOnly,
    Reject(RejectReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RejectReason {
    Blocked,
    /// Pending already holds the maximum for this sender or in total.
    PendingFull,
    /// Larger than the per-file limit for untrusted senders.
    TooLarge,
    /// Clipboard sync from a peer that may not sync with us.
    SyncNotAllowed,
    /// The remote side refused without saying why, e.g. a LocalSend user pressed Decline.
    Declined,
}

/// How full Pending is, passed to the policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PendingStats {
    pub from_sender: usize,
    pub total: usize,
}

/// Limits for content from untrusted senders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub pending_per_peer: usize,
    pub pending_total: usize,
    pub max_file_size: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            pending_per_peer: 5,
            pending_total: 20,
            max_file_size: 2 * 1024 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Incoming,
    Outgoing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryKind {
    /// A file in the file area. Only the path is kept, never a copy.
    File { name: String, path: PathBuf },
    /// A text in the clipboard history.
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub direction: Direction,
    pub peer: Fingerprint,
    pub kind: HistoryKind,
    pub at: SystemTime,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerView {
    pub record: PeerRecord,
    pub online: bool,
    /// How the peer was last reached; `None` until it has been seen this session.
    pub via: Option<Via>,
    /// Name to display: the alias, plus [`Fingerprint::short`] when another peer has the same alias.
    pub display_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingView {
    pub id: ItemId,
    pub item: IncomingItem,
}

/// Result of a send request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    Delivered,
    /// The peer is offline; the item waits in the outbox and is sent when it comes back.
    Queued,
}

/// An item waiting in the outbox for a peer to come back online.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedItem {
    pub to: Fingerprint,
    /// Files are kept by path and read when they are finally sent.
    pub content: Content,
    pub queued_at: SystemTime,
}

/// One-off messages for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// A queued file could not be sent, e.g. because it was deleted meanwhile.
    SendFailed { peer: Fingerprint, name: String },
    /// The same key is in use at two places at once, e.g. after cloning a virtual machine.
    DuplicateIdentity { peer: Fingerprint },
}

/// Everything the island needs to draw itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IslandState {
    pub peers: Vec<PeerView>,
    pub pending: Vec<PendingView>,
    pub history: Vec<HistoryEntry>,
    pub queued: Vec<QueuedItem>,
    /// Peers whose key was seen at two places at once.
    pub conflicts: Vec<Fingerprint>,
}
