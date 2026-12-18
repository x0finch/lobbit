//! In-memory implementations of every layer, for tests and for running the core without a Mac.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, Weak},
};

use async_trait::async_trait;
use futures::{
    channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender},
    stream::{self, BoxStream, StreamExt},
};

use crate::{
    error::{Error, Result},
    node::{Node, Parts},
    policy::DefaultPolicy,
    traits::*,
    types::*,
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Shared handles to the fakes of one node, so tests can inspect what happened.
#[derive(Clone, Default)]
pub struct Probe {
    pub inbox: Arc<MemoryInbox>,
    pub pasteboard: Arc<MemoryPasteboard>,
    pub presenter: Arc<RecordingPresenter>,
}

/// Build a node whose layers are all in-memory fakes.
pub fn memory_node(me: Fingerprint) -> (Arc<Node>, Probe) {
    let probe = Probe::default();
    let parts = Parts {
        policy: Box::new(DefaultPolicy::default()),
        inbox: Box::new(Shared(probe.inbox.clone())),
        pending: Box::new(MemoryPending::default()),
        history: Box::new(MemoryHistory::default()),
        registry: Box::new(MemoryRegistry::default()),
        outbox: Box::new(MemoryOutbox::default()),
        pasteboard: Box::new(Shared(probe.pasteboard.clone())),
        presenter: Box::new(Shared(probe.presenter.clone())),
    };
    (Arc::new(Node::new(me, parts)), probe)
}

/// Lets a test keep an `Arc` to a fake that the node owns as a `Box<dyn Trait>`.
struct Shared<T>(Arc<T>);

// ---- Storage --------------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct MemoryInbox {
    landed: Mutex<Vec<(FileContent, bool)>>,
}

impl MemoryInbox {
    /// Files landed so far, with their quarantine flag.
    pub fn landed(&self) -> Vec<(FileContent, bool)> {
        lock(&self.landed).clone()
    }
}

impl Inbox for Shared<MemoryInbox> {
    fn land(&self, file: FileContent, quarantine: bool) -> Result<PathBuf> {
        let path = PathBuf::from("/inbox").join(&file.name);
        lock(&self.0.landed).push((file, quarantine));
        Ok(path)
    }
}

#[derive(Debug, Default)]
pub struct MemoryPending {
    items: Mutex<Vec<(ItemId, IncomingItem)>>,
    next: Mutex<u64>,
}
// The fake keeps no arrival times, so `expire` only honours a cutoff in the future.

impl PendingStore for MemoryPending {
    fn hold(&self, item: IncomingItem) -> Result<ItemId> {
        let mut next = lock(&self.next);
        *next += 1;
        let id = ItemId(*next);
        lock(&self.items).push((id, item));
        Ok(id)
    }

    fn release(&self, id: ItemId) -> Option<IncomingItem> {
        let mut items = lock(&self.items);
        let at = items.iter().position(|(i, _)| *i == id)?;
        Some(items.remove(at).1)
    }

    fn discard(&self, id: ItemId) -> bool {
        self.release(id).is_some()
    }

    fn discard_from(&self, sender: &Fingerprint) {
        lock(&self.items).retain(|(_, item)| item.sender != *sender);
    }

    fn stats(&self, sender: &Fingerprint) -> PendingStats {
        let items = lock(&self.items);
        PendingStats {
            from_sender: items.iter().filter(|(_, i)| i.sender == *sender).count(),
            total: items.len(),
        }
    }

    fn expire(&self, cutoff: std::time::SystemTime) -> usize {
        if cutoff <= std::time::SystemTime::now() {
            return 0;
        }
        let mut items = lock(&self.items);
        let n = items.len();
        items.clear();
        n
    }

    fn list(&self) -> Vec<PendingView> {
        lock(&self.items)
            .iter()
            .rev()
            .map(|(id, item)| PendingView {
                id: *id,
                item: item.clone(),
            })
            .collect()
    }
}

#[derive(Debug, Default)]
pub struct MemoryHistory {
    entries: Mutex<Vec<HistoryEntry>>,
}

impl History for MemoryHistory {
    fn record(&self, entry: HistoryEntry) -> Result<()> {
        lock(&self.entries).push(entry);
        Ok(())
    }

    fn recent(&self, limit: usize) -> Vec<HistoryEntry> {
        lock(&self.entries)
            .iter()
            .rev()
            .take(limit)
            .cloned()
            .collect()
    }

    fn clear_texts(&self) -> Result<()> {
        lock(&self.entries).retain(|e| !matches!(e.kind, HistoryKind::Text(_)));
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryRegistry {
    records: Mutex<HashMap<Fingerprint, PeerRecord>>,
}

impl PeerRegistry for MemoryRegistry {
    fn get(&self, fingerprint: &Fingerprint) -> Option<PeerRecord> {
        lock(&self.records).get(fingerprint).cloned()
    }

    fn put(&self, record: PeerRecord) -> Result<()> {
        lock(&self.records).insert(record.fingerprint, record);
        Ok(())
    }

    fn all(&self) -> Vec<PeerRecord> {
        let mut all: Vec<_> = lock(&self.records).values().cloned().collect();
        all.sort_by(|a, b| {
            a.alias
                .cmp(&b.alias)
                .then(a.fingerprint.cmp(&b.fingerprint))
        });
        all
    }
}

#[derive(Debug, Default)]
pub struct MemoryOutbox {
    items: Mutex<Vec<QueuedItem>>,
}

impl Outbox for MemoryOutbox {
    fn push(&self, item: QueuedItem) -> Result<()> {
        lock(&self.items).push(item);
        Ok(())
    }

    fn take_for(&self, to: &Fingerprint) -> Vec<QueuedItem> {
        let mut items = lock(&self.items);
        let (taken, kept) = items.drain(..).partition(|i| i.to == *to);
        *items = kept;
        taken
    }

    fn list(&self) -> Vec<QueuedItem> {
        lock(&self.items).clone()
    }

    fn expire(&self, cutoff: std::time::SystemTime) -> Vec<QueuedItem> {
        let mut items = lock(&self.items);
        let (old, kept) = items.drain(..).partition(|i| i.queued_at < cutoff);
        *items = kept;
        old
    }
}

// ---- Shell bridges --------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct MemoryPasteboard {
    text: Mutex<Option<String>>,
}

impl MemoryPasteboard {
    pub fn text(&self) -> Option<String> {
        lock(&self.text).clone()
    }
}

impl Pasteboard for Shared<MemoryPasteboard> {
    fn write_text(&self, text: &str) -> Result<()> {
        *lock(&self.0.text) = Some(text.to_owned());
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct RecordingPresenter {
    last: Mutex<IslandState>,
    codes: Mutex<Vec<(Fingerprint, ShortCode)>>,
    notices: Mutex<Vec<Notice>>,
}

impl RecordingPresenter {
    pub fn last(&self) -> IslandState {
        lock(&self.last).clone()
    }

    pub fn codes_shown(&self) -> Vec<(Fingerprint, ShortCode)> {
        lock(&self.codes).clone()
    }

    pub fn notices(&self) -> Vec<Notice> {
        lock(&self.notices).clone()
    }
}

impl Presenter for Shared<RecordingPresenter> {
    fn render(&self, state: IslandState) {
        *lock(&self.0.last) = state;
    }

    fn show_short_code(&self, peer: Fingerprint, code: ShortCode) {
        lock(&self.0.codes).push((peer, code));
    }

    fn notice(&self, notice: Notice) {
        lock(&self.0.notices).push(notice);
    }
}

// ---- Discovery and transport ----------------------------------------------------------------

/// Discovery fed by hand: call [`FakeDiscovery::announce`].
pub struct FakeDiscovery {
    tx: UnboundedSender<PeerAnnouncement>,
    rx: Mutex<Option<UnboundedReceiver<PeerAnnouncement>>>,
}

impl Default for FakeDiscovery {
    fn default() -> Self {
        let (tx, rx) = unbounded();
        Self {
            tx,
            rx: Mutex::new(Some(rx)),
        }
    }
}

impl FakeDiscovery {
    pub fn announce(&self, ann: PeerAnnouncement) {
        let _ = self.tx.unbounded_send(ann);
    }
}

impl Discovery for FakeDiscovery {
    /// The stream can be taken once; later calls get an empty stream.
    fn announcements(&self) -> BoxStream<'static, PeerAnnouncement> {
        match lock(&self.rx).take() {
            Some(rx) => rx.boxed(),
            None => stream::empty().boxed(),
        }
    }
}

/// A network of in-memory nodes. Peers deliver by calling the target node directly.
#[derive(Default)]
pub struct FakeNetwork {
    nodes: Mutex<HashMap<Fingerprint, Weak<Node>>>,
}

impl FakeNetwork {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Remove a node from the network, as if it went offline.
    pub fn leave(&self, fingerprint: &Fingerprint) {
        lock(&self.nodes).remove(fingerprint);
    }

    pub fn join(&self, node: &Arc<Node>) {
        lock(&self.nodes).insert(node.fingerprint(), Arc::downgrade(node));
    }

    fn node(&self, fingerprint: &Fingerprint) -> Result<Arc<Node>> {
        lock(&self.nodes)
            .get(fingerprint)
            .and_then(Weak::upgrade)
            .ok_or(Error::Offline)
    }

    /// Make `a` and `b` see each other as native peers on the LAN.
    pub fn link(self: &Arc<Self>, a: &Arc<Node>, a_alias: &str, b: &Arc<Node>, b_alias: &str) {
        self.join(a);
        self.join(b);
        self.introduce(a, b, b_alias, PeerKind::Native);
        self.introduce(b, a, a_alias, PeerKind::Native);
    }

    /// Tell `to` about `peer`, as `kind`.
    pub fn introduce(
        self: &Arc<Self>,
        to: &Arc<Node>,
        peer: &Arc<Node>,
        alias: &str,
        kind: PeerKind,
    ) {
        let ann = PeerAnnouncement {
            fingerprint: peer.fingerprint(),
            alias: alias.to_owned(),
            kind,
            address: SocketAddr::from((Ipv4Addr::LOCALHOST, 53317)),
            via: Via::Lan,
        };
        let handle = Arc::new(FakePeer {
            from: to.fingerprint(),
            to: peer.fingerprint(),
            kind,
            net: Arc::clone(self),
        });
        to.peer_seen(&ann, handle)
            .expect("fake registry never fails");
    }
}

/// The peer `to`, as seen from node `from`.
pub struct FakePeer {
    from: Fingerprint,
    to: Fingerprint,
    kind: PeerKind,
    net: Arc<FakeNetwork>,
}

#[async_trait]
impl Peer for FakePeer {
    fn fingerprint(&self) -> Fingerprint {
        self.to
    }

    fn capabilities(&self) -> Capabilities {
        match self.kind {
            PeerKind::Native => {
                Capabilities::FILES
                    | Capabilities::TEXT
                    | Capabilities::CLIPBOARD_SYNC
                    | Capabilities::SHORT_CODE
            }
            PeerKind::LocalSend => Capabilities::FILES | Capabilities::TEXT,
        }
    }

    async fn send(&self, item: OutgoingItem) -> Result<Delivered> {
        let target = self.net.node(&self.to)?;
        target.receive(IncomingItem {
            sender: self.from,
            content: item.content,
            origin: item.origin,
        })?;
        Ok(Delivered)
    }

    async fn show_short_code(&self, code: ShortCode) -> Result<()> {
        if self.kind != PeerKind::Native {
            return Err(Error::Unsupported);
        }
        let shown = self.net.node(&self.to)?.short_code_requested(&self.from);
        debug_assert_eq!(shown, code, "both sides derive the same code");
        Ok(())
    }
}
