//! The default receive policy, used on every device.

use crate::{traits::ReceivePolicy, types::*};

#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultPolicy {
    pub limits: Limits,
}

impl ReceivePolicy for DefaultPolicy {
    fn decide(
        &self,
        item: &IncomingItem,
        sender: Option<&PeerRecord>,
        pending: PendingStats,
    ) -> Decision {
        let trust = sender.map(|s| s.trust).unwrap_or_default();
        match (trust, item.origin) {
            (Trust::Blocked, _) => Decision::Reject(RejectReason::Blocked),

            (Trust::Trusted, Origin::Manual) => Decision::Land,

            (Trust::Trusted, Origin::AutoSync) => {
                let sender = sender.expect("trusted implies a record");
                match (&item.content, sender.kind) {
                    (Content::Text(_), PeerKind::Native) if sender.auto_receive => Decision::Land,
                    (Content::Text(_), PeerKind::Native) => Decision::RecordOnly,
                    _ => Decision::Reject(RejectReason::SyncNotAllowed),
                }
            }

            (Trust::Untrusted, Origin::AutoSync) => Decision::Reject(RejectReason::SyncNotAllowed),

            (Trust::Untrusted, Origin::Manual) => {
                if let Content::File(f) = &item.content {
                    if f.size > self.limits.max_file_size {
                        return Decision::Reject(RejectReason::TooLarge);
                    }
                }
                if pending.from_sender >= self.limits.pending_per_peer
                    || pending.total >= self.limits.pending_total
                {
                    return Decision::Reject(RejectReason::PendingFull);
                }
                Decision::Hold
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(n: u8) -> Fingerprint {
        Fingerprint([n; 32])
    }

    fn record(trust: Trust, kind: PeerKind, auto_receive: bool) -> PeerRecord {
        PeerRecord {
            trust,
            auto_receive,
            ..PeerRecord::new(fp(1), "peer", kind)
        }
    }

    fn text(origin: Origin) -> IncomingItem {
        IncomingItem {
            sender: fp(1),
            content: Content::Text("hello".into()),
            origin,
        }
    }

    fn file(size: u64) -> IncomingItem {
        IncomingItem {
            sender: fp(1),
            content: Content::File(FileContent {
                name: "a.bin".into(),
                size,
                path: "/tmp/a.bin".into(),
            }),
            origin: Origin::Manual,
        }
    }

    const EMPTY: PendingStats = PendingStats {
        from_sender: 0,
        total: 0,
    };

    #[test]
    fn blocked_is_rejected() {
        let p = DefaultPolicy::default();
        let r = record(Trust::Blocked, PeerKind::Native, false);
        assert_eq!(
            p.decide(&file(1), Some(&r), EMPTY),
            Decision::Reject(RejectReason::Blocked)
        );
    }

    #[test]
    fn trusted_manual_lands() {
        let p = DefaultPolicy::default();
        let r = record(Trust::Trusted, PeerKind::LocalSend, false);
        assert_eq!(p.decide(&file(1), Some(&r), EMPTY), Decision::Land);
        assert_eq!(
            p.decide(&text(Origin::Manual), Some(&r), EMPTY),
            Decision::Land
        );
    }

    #[test]
    fn untrusted_and_unknown_are_held() {
        let p = DefaultPolicy::default();
        let r = record(Trust::Untrusted, PeerKind::Native, false);
        assert_eq!(p.decide(&file(1), Some(&r), EMPTY), Decision::Hold);
        assert_eq!(p.decide(&file(1), None, EMPTY), Decision::Hold);
    }

    #[test]
    fn pending_limits_are_per_peer_and_total() {
        let p = DefaultPolicy::default();
        let full_peer = PendingStats {
            from_sender: 5,
            total: 5,
        };
        let full_total = PendingStats {
            from_sender: 0,
            total: 20,
        };
        let room = PendingStats {
            from_sender: 4,
            total: 19,
        };
        let full = Decision::Reject(RejectReason::PendingFull);
        assert_eq!(p.decide(&file(1), None, full_peer), full);
        assert_eq!(p.decide(&file(1), None, full_total), full);
        assert_eq!(p.decide(&file(1), None, room), Decision::Hold);
    }

    #[test]
    fn oversized_file_from_untrusted_is_rejected() {
        let p = DefaultPolicy::default();
        assert_eq!(
            p.decide(&file(3 * 1024 * 1024 * 1024), None, EMPTY),
            Decision::Reject(RejectReason::TooLarge)
        );
    }

    #[test]
    fn auto_sync_follows_the_receive_switch() {
        let p = DefaultPolicy::default();
        let on = record(Trust::Trusted, PeerKind::Native, true);
        let off = record(Trust::Trusted, PeerKind::Native, false);
        let item = text(Origin::AutoSync);
        assert_eq!(p.decide(&item, Some(&on), EMPTY), Decision::Land);
        assert_eq!(p.decide(&item, Some(&off), EMPTY), Decision::RecordOnly);
    }

    #[test]
    fn auto_sync_needs_a_trusted_native_peer() {
        let p = DefaultPolicy::default();
        let no = Decision::Reject(RejectReason::SyncNotAllowed);
        let item = text(Origin::AutoSync);
        let untrusted = record(Trust::Untrusted, PeerKind::Native, true);
        let localsend = record(Trust::Trusted, PeerKind::LocalSend, true);
        assert_eq!(p.decide(&item, Some(&untrusted), EMPTY), no);
        assert_eq!(p.decide(&item, Some(&localsend), EMPTY), no);
        assert_eq!(p.decide(&item, None, EMPTY), no);
    }
}
