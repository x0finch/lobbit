//! The node wires the layers together. It holds no platform code.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::SystemTime,
};

use crate::{
    error::{Error, Result},
    short_code,
    traits::*,
    types::*,
};

/// Number of history entries the island shows.
const HISTORY_SHOWN: usize = 50;

/// The layer implementations a device assembles at startup.
pub struct Parts {
    pub policy: Box<dyn ReceivePolicy>,
    pub inbox: Box<dyn Inbox>,
    pub pending: Box<dyn PendingStore>,
    pub history: Box<dyn History>,
    pub registry: Box<dyn PeerRegistry>,
    pub pasteboard: Box<dyn Pasteboard>,
    pub presenter: Box<dyn Presenter>,
}

/// One device running Lobbit.
pub struct Node {
    me: Fingerprint,
    parts: Parts,
    peers: Mutex<HashMap<Fingerprint, Arc<dyn Peer>>>,
    online: Mutex<HashSet<Fingerprint>>,
}

impl Node {
    pub fn new(me: Fingerprint, parts: Parts) -> Self {
        Self {
            me,
            parts,
            peers: Mutex::new(HashMap::new()),
            online: Mutex::new(HashSet::new()),
        }
    }

    pub fn fingerprint(&self) -> Fingerprint {
        self.me
    }

    // ---- Discovery -------------------------------------------------------------------------

    /// A discovery layer saw `ann`, and the transport built `peer` for it.
    pub fn peer_seen(&self, ann: &PeerAnnouncement, peer: Arc<dyn Peer>) -> Result<()> {
        if ann.fingerprint == self.me {
            return Ok(());
        }
        let mut record = self
            .parts
            .registry
            .get(&ann.fingerprint)
            .unwrap_or_else(|| PeerRecord::new(ann.fingerprint, ann.alias.clone(), ann.kind));
        record.alias.clone_from(&ann.alias);
        if ann.via == Via::Manual {
            record.added = true;
        }
        self.parts.registry.put(record)?;
        self.lock_peers().insert(ann.fingerprint, peer);
        self.lock_online().insert(ann.fingerprint);
        self.render();
        Ok(())
    }

    pub fn peer_lost(&self, fingerprint: &Fingerprint) {
        self.lock_online().remove(fingerprint);
        self.render();
    }

    // ---- Receiving -------------------------------------------------------------------------

    /// Entry point for everything a transport receives. Goes through the policy, always.
    pub fn receive(&self, item: IncomingItem) -> Result<Decision> {
        let sender = self.parts.registry.get(&item.sender);
        let stats = self.parts.pending.stats(&item.sender);
        let decision = self.parts.policy.decide(&item, sender.as_ref(), stats);
        match decision {
            Decision::Land => self.land(item, false)?,
            Decision::Hold => {
                self.parts.pending.hold(item)?;
            }
            Decision::RecordOnly => {
                if let Content::Text(text) = item.content {
                    self.record(Direction::Incoming, item.sender, HistoryKind::Text(text))?;
                }
            }
            Decision::Reject(reason) => return Err(Error::Rejected(reason)),
        }
        self.render();
        Ok(decision)
    }

    /// Land a pending item. Files accepted from Pending are quarantined.
    pub fn accept(&self, id: ItemId) -> Result<()> {
        let item = self.parts.pending.release(id).ok_or(Error::NotFound)?;
        let sender = item.sender;
        self.land(item, true)?;
        self.update(&sender, |r| r.added = true)?;
        self.render();
        Ok(())
    }

    pub fn discard(&self, id: ItemId) -> Result<()> {
        self.parts.pending.release(id).ok_or(Error::NotFound)?;
        self.render();
        Ok(())
    }

    fn land(&self, item: IncomingItem, quarantine: bool) -> Result<()> {
        match item.content {
            Content::File(file) => {
                let name = file.name.clone();
                let path = self.parts.inbox.land(file, quarantine)?;
                self.record(
                    Direction::Incoming,
                    item.sender,
                    HistoryKind::File { name, path },
                )
            }
            Content::Text(text) => {
                self.parts.pasteboard.write_text(&text)?;
                self.record(Direction::Incoming, item.sender, HistoryKind::Text(text))
            }
        }
    }

    // ---- Sending ---------------------------------------------------------------------------

    /// Send content the user picked for one peer.
    pub async fn send(&self, to: &Fingerprint, content: Content) -> Result<Delivered> {
        self.send_with(to, content, Origin::Manual).await
    }

    /// The user copied text. Send it to every trusted native peer with auto-send on.
    /// Returns the peers it was delivered to.
    pub async fn local_copy(&self, text: &str) -> Vec<Fingerprint> {
        let targets: Vec<_> = self
            .parts
            .registry
            .all()
            .into_iter()
            .filter(|r| r.can_auto_sync() && r.auto_send)
            .map(|r| r.fingerprint)
            .collect();
        let mut delivered = Vec::new();
        for to in targets {
            let content = Content::Text(text.to_owned());
            if self.send_with(&to, content, Origin::AutoSync).await.is_ok() {
                delivered.push(to);
            }
        }
        delivered
    }

    async fn send_with(
        &self,
        to: &Fingerprint,
        content: Content,
        origin: Origin,
    ) -> Result<Delivered> {
        let record = self.parts.registry.get(to).ok_or(Error::UnknownPeer)?;
        if record.trust == Trust::Blocked {
            return Err(Error::Rejected(RejectReason::Blocked));
        }
        let peer = self.peer(to)?;
        let kind = match &content {
            Content::File(f) => HistoryKind::File {
                name: f.name.clone(),
                path: f.path.clone(),
            },
            Content::Text(t) => HistoryKind::Text(t.clone()),
        };
        let delivered = peer.send(OutgoingItem { content, origin }).await?;
        self.record(Direction::Outgoing, *to, kind)?;
        self.render();
        Ok(delivered)
    }

    // ---- Trust -----------------------------------------------------------------------------

    /// Start confirming trust. Native peers show the same code on their island; the returned
    /// code is shown here. LocalSend peers return `None`: confirm by fingerprint instead.
    pub async fn begin_trust(&self, with: &Fingerprint) -> Result<Option<ShortCode>> {
        let peer = self.peer(with)?;
        if !peer.capabilities().contains(Capabilities::SHORT_CODE) {
            return Ok(None);
        }
        let code = short_code::derive(&self.me, with);
        peer.show_short_code(code).await?;
        Ok(Some(code))
    }

    /// A peer is confirming trust with us and asks us to show the code.
    pub fn short_code_requested(&self, from: &Fingerprint) -> ShortCode {
        let code = short_code::derive(&self.me, from);
        self.parts.presenter.show_short_code(*from, code);
        code
    }

    /// The user compared the codes (or the fingerprint) and confirmed.
    pub fn confirm_trust(&self, fingerprint: &Fingerprint) -> Result<()> {
        self.update(fingerprint, |r| {
            r.trust = Trust::Trusted;
            r.added = true;
        })?;
        self.render();
        Ok(())
    }

    pub fn untrust(&self, fingerprint: &Fingerprint) -> Result<()> {
        self.update(fingerprint, |r| {
            r.trust = Trust::Untrusted;
            r.auto_send = false;
            r.auto_receive = false;
        })?;
        self.render();
        Ok(())
    }

    /// Block a peer and drop everything it left in Pending.
    pub fn block(&self, fingerprint: &Fingerprint) -> Result<()> {
        self.update(fingerprint, |r| {
            r.trust = Trust::Blocked;
            r.auto_send = false;
            r.auto_receive = false;
        })?;
        self.parts.pending.discard_from(fingerprint);
        self.render();
        Ok(())
    }

    pub fn unblock(&self, fingerprint: &Fingerprint) -> Result<()> {
        self.update(fingerprint, |r| r.trust = Trust::Untrusted)?;
        self.render();
        Ok(())
    }

    /// Turn the clipboard auto-sync switches. Only trusted native peers may have them on.
    pub fn set_auto_sync(
        &self,
        fingerprint: &Fingerprint,
        send: bool,
        receive: bool,
    ) -> Result<()> {
        let record = self
            .parts
            .registry
            .get(fingerprint)
            .ok_or(Error::UnknownPeer)?;
        if (send || receive) && !record.can_auto_sync() {
            return Err(Error::Unsupported);
        }
        self.update(fingerprint, |r| {
            r.auto_send = send;
            r.auto_receive = receive;
        })?;
        self.render();
        Ok(())
    }

    // ---- State -----------------------------------------------------------------------------

    pub fn state(&self) -> IslandState {
        let records = self.parts.registry.all();
        let online = self.lock_online().clone();
        let mut alias_count: HashMap<&str, usize> = HashMap::new();
        for r in &records {
            *alias_count.entry(r.alias.as_str()).or_default() += 1;
        }
        let peers = records
            .iter()
            .map(|r| PeerView {
                display_name: if alias_count[r.alias.as_str()] > 1 {
                    format!("{} {}", r.alias, r.fingerprint.short())
                } else {
                    r.alias.clone()
                },
                online: online.contains(&r.fingerprint),
                record: r.clone(),
            })
            .collect();
        IslandState {
            peers,
            pending: self.parts.pending.list(),
            history: self.parts.history.recent(HISTORY_SHOWN),
        }
    }

    fn render(&self) {
        self.parts.presenter.render(self.state());
    }

    // ---- Helpers ---------------------------------------------------------------------------

    fn peer(&self, fingerprint: &Fingerprint) -> Result<Arc<dyn Peer>> {
        if !self.lock_online().contains(fingerprint) {
            return Err(Error::Offline);
        }
        self.lock_peers()
            .get(fingerprint)
            .cloned()
            .ok_or(Error::UnknownPeer)
    }

    fn update(&self, fingerprint: &Fingerprint, f: impl FnOnce(&mut PeerRecord)) -> Result<()> {
        let mut record = self
            .parts
            .registry
            .get(fingerprint)
            .ok_or(Error::UnknownPeer)?;
        f(&mut record);
        self.parts.registry.put(record)
    }

    fn record(&self, direction: Direction, peer: Fingerprint, kind: HistoryKind) -> Result<()> {
        self.parts.history.record(HistoryEntry {
            direction,
            peer,
            kind,
            at: SystemTime::now(),
        })
    }

    fn lock_peers(&self) -> std::sync::MutexGuard<'_, HashMap<Fingerprint, Arc<dyn Peer>>> {
        self.peers.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_online(&self) -> std::sync::MutexGuard<'_, HashSet<Fingerprint>> {
        self.online.lock().unwrap_or_else(|e| e.into_inner())
    }
}
