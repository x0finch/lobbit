//! The node wires the layers together. It holds no platform code.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime},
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
    pub outbox: Box<dyn Outbox>,
    pub pasteboard: Box<dyn Pasteboard>,
    pub presenter: Box<dyn Presenter>,
}

/// One device running Lobbit.
pub struct Node {
    me: Fingerprint,
    parts: Parts,
    peers: Mutex<HashMap<Fingerprint, Arc<dyn Peer>>>,
    online: Mutex<HashSet<Fingerprint>>,
    conflicts: Mutex<HashSet<Fingerprint>>,
    vias: Mutex<HashMap<Fingerprint, Via>>,
}

impl Node {
    pub fn new(me: Fingerprint, parts: Parts) -> Self {
        Self {
            me,
            parts,
            peers: Mutex::new(HashMap::new()),
            online: Mutex::new(HashSet::new()),
            conflicts: Mutex::new(HashSet::new()),
            vias: Mutex::new(HashMap::new()),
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
        lock(&self.vias).insert(ann.fingerprint, ann.via);
        self.render();
        Ok(())
    }

    /// The same key was seen at two places at once, e.g. a cloned virtual machine.
    pub fn identity_conflict(&self, fingerprint: &Fingerprint) {
        let fresh = lock(&self.conflicts).insert(*fingerprint);
        if fresh {
            self.parts
                .presenter
                .notice(Notice::DuplicateIdentity { peer: *fingerprint });
            self.render();
        }
    }

    pub fn peer_lost(&self, fingerprint: &Fingerprint) {
        self.lock_online().remove(fingerprint);
        self.render();
    }

    // ---- Receiving -------------------------------------------------------------------------

    /// Ask the policy before a transfer starts, so a transport can refuse early instead of
    /// receiving bytes that would be rejected. The final decision is still made by [`Self::receive`].
    pub fn precheck(&self, sender: &Fingerprint, content: &Content, origin: Origin) -> Result<()> {
        let item = IncomingItem {
            sender: *sender,
            content: content.clone(),
            origin,
        };
        let record = self.parts.registry.get(sender);
        let stats = self.parts.pending.stats(sender);
        match self.parts.policy.decide(&item, record.as_ref(), stats) {
            Decision::Reject(reason) => Err(Error::Rejected(reason)),
            _ => Ok(()),
        }
    }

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
        if let Err(e) = self.land(item.clone(), true) {
            // Keep it in Pending so the user can try again or discard it.
            self.parts.pending.hold(item)?;
            self.render();
            return Err(e);
        }
        match self.update(&sender, |r| r.added = true) {
            Ok(()) | Err(Error::UnknownPeer) => {}
            Err(e) => return Err(e),
        }
        self.render();
        Ok(())
    }

    pub fn discard(&self, id: ItemId) -> Result<()> {
        if !self.parts.pending.discard(id) {
            return Err(Error::NotFound);
        }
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

    /// Send content the user picked for one peer. If the peer is offline, queue it.
    pub async fn send(&self, to: &Fingerprint, content: Content) -> Result<SendOutcome> {
        match self.send_with(to, content.clone(), Origin::Manual).await {
            Ok(Delivered) => Ok(SendOutcome::Delivered),
            Err(Error::Offline) => {
                self.parts.outbox.push(QueuedItem {
                    to: *to,
                    content,
                    queued_at: SystemTime::now(),
                })?;
                self.render();
                Ok(SendOutcome::Queued)
            }
            Err(e) => Err(e),
        }
    }

    /// Send what was queued for a peer that just came back. Files that no longer exist are
    /// reported and dropped; items that still cannot be delivered go back into the queue.
    pub async fn flush(&self, to: &Fingerprint) {
        for item in self.parts.outbox.take_for(to) {
            if let Content::File(f) = &item.content {
                if !f.path.exists() {
                    self.parts.presenter.notice(Notice::SendFailed {
                        peer: item.to,
                        name: f.name.clone(),
                    });
                    continue;
                }
            }
            match self
                .send_with(to, item.content.clone(), Origin::Manual)
                .await
            {
                Ok(_) => {}
                Err(Error::Offline) => {
                    let _ = self.parts.outbox.push(item);
                }
                Err(_) => {
                    if let Content::File(f) = &item.content {
                        self.parts.presenter.notice(Notice::SendFailed {
                            peer: item.to,
                            name: f.name.clone(),
                        });
                    }
                }
            }
        }
        self.render();
    }

    /// Delete pending items older than `max_age` (24 hours in the app).
    pub fn expire_pending(&self, max_age: Duration) {
        let cutoff = SystemTime::now()
            .checked_sub(max_age)
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if self.parts.pending.expire(cutoff) > 0 {
            self.render();
        }
    }

    /// The "clear" button of the clipboard history.
    pub fn clear_clipboard_history(&self) -> Result<()> {
        self.parts.history.clear_texts()?;
        self.render();
        Ok(())
    }

    /// Drop queued items older than `max_age` (7 days by default in the app).
    pub fn expire_queue(&self, max_age: Duration) {
        let cutoff = SystemTime::now()
            .checked_sub(max_age)
            .unwrap_or(SystemTime::UNIX_EPOCH);
        for item in self.parts.outbox.expire(cutoff) {
            self.parts.presenter.notice(Notice::SendFailed {
                peer: item.to,
                name: item.content.label().to_owned(),
            });
        }
        self.render();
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
        let vias = lock(&self.vias).clone();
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
                via: vias.get(&r.fingerprint).copied(),
                record: r.clone(),
            })
            .collect();
        let mut conflicts: Vec<_> = lock(&self.conflicts).iter().copied().collect();
        conflicts.sort();
        IslandState {
            peers,
            pending: self.parts.pending.list(),
            history: self.parts.history.recent(HISTORY_SHOWN),
            queued: self.parts.outbox.list(),
            conflicts,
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

    fn lock_peers(&self) -> MutexGuard<'_, HashMap<Fingerprint, Arc<dyn Peer>>> {
        lock(&self.peers)
    }

    fn lock_online(&self) -> MutexGuard<'_, HashSet<Fingerprint>> {
        lock(&self.online)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
