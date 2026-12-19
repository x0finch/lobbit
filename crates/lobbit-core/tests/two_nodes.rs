//! Two in-memory nodes exchanging content over the fake network.

use futures::executor::block_on;
use lobbit_core::{fakes::*, *};

fn file(name: &str, size: u64) -> Content {
    Content::File(FileContent {
        name: name.into(),
        size,
        path: format!("/staged/{name}").into(),
    })
}

struct Pair {
    a: std::sync::Arc<Node>,
    b: std::sync::Arc<Node>,
    b_probe: Probe,
    a_probe: Probe,
    fa: Fingerprint,
    fb: Fingerprint,
}

fn pair() -> Pair {
    let fa = Fingerprint::of_certificate(b"laptop certificate");
    let fb = Fingerprint::of_certificate(b"vm certificate");
    let (a, a_probe) = memory_node(fa);
    let (b, b_probe) = memory_node(fb);
    FakeNetwork::new().link(&a, "MacBook", &b, "VM");
    Pair {
        a,
        b,
        a_probe,
        b_probe,
        fa,
        fb,
    }
}

#[test]
fn untrusted_file_waits_in_pending_then_lands_quarantined() {
    let p = pair();

    block_on(p.a.send(&p.fb, file("report.pdf", 10))).unwrap();
    assert!(
        p.b_probe.inbox.landed().is_empty(),
        "nothing lands before accept"
    );
    let pending = p.b.state().pending;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].item.sender, p.fa);

    p.b.accept(pending[0].id).unwrap();
    let landed = p.b_probe.inbox.landed();
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].0.name, "report.pdf");
    assert!(landed[0].1, "accepted from Pending means quarantined");
    assert!(p.b.state().pending.is_empty());
    assert!(p
        .b
        .state()
        .peers
        .iter()
        .any(|v| v.record.fingerprint == p.fa && v.record.added));
}

#[test]
fn trusted_content_lands_directly() {
    let p = pair();
    p.b.confirm_trust(&p.fa).unwrap();

    block_on(p.a.send(&p.fb, file("photo.png", 10))).unwrap();
    let landed = p.b_probe.inbox.landed();
    assert_eq!(landed.len(), 1);
    assert!(!landed[0].1, "trusted files are not quarantined");

    block_on(p.a.send(&p.fb, Content::Text("hello".into()))).unwrap();
    assert_eq!(p.b_probe.pasteboard.text().as_deref(), Some("hello"));
}

#[test]
fn short_code_is_the_same_on_both_screens() {
    let p = pair();
    let code = block_on(p.a.begin_trust(&p.fb))
        .unwrap()
        .expect("native peers show a code");
    assert_eq!(p.b_probe.presenter.codes_shown(), vec![(p.fa, code)]);
    p.a.confirm_trust(&p.fb).unwrap();
    let me_on_a =
        p.a.state()
            .peers
            .into_iter()
            .find(|v| v.record.fingerprint == p.fb)
            .unwrap();
    assert_eq!(me_on_a.record.trust, Trust::Trusted);
}

#[test]
fn localsend_peers_have_no_short_code() {
    let fa = Fingerprint([1; 32]);
    let fb = Fingerprint([2; 32]);
    let (a, _) = memory_node(fa);
    let (b, _) = memory_node(fb);
    let net = FakeNetwork::new();
    net.join(&a);
    net.join(&b);
    net.introduce(&a, &b, "Phone", PeerKind::LocalSend);
    assert_eq!(block_on(a.begin_trust(&fb)).unwrap(), None);
    assert!(
        a.set_auto_sync(&fb, true, false).is_err(),
        "no auto-sync even before trust"
    );
    a.confirm_trust(&fb).unwrap();
    assert!(
        a.set_auto_sync(&fb, true, false).is_err(),
        "no auto-sync for LocalSend"
    );
}

#[test]
fn pending_is_capped_per_sender() {
    let p = pair();
    for i in 0..5 {
        block_on(p.a.send(&p.fb, file(&format!("f{i}"), 1))).unwrap();
    }
    let sixth = block_on(p.a.send(&p.fb, file("f5", 1)));
    assert!(matches!(
        sixth,
        Err(Error::Rejected(RejectReason::PendingFull))
    ));
    assert_eq!(p.b.state().pending.len(), 5);
}

#[test]
fn blocking_drops_pending_and_rejects_new_content() {
    let p = pair();
    block_on(p.a.send(&p.fb, file("x", 1))).unwrap();
    p.b.block(&p.fa).unwrap();
    assert!(p.b.state().pending.is_empty());
    let again = block_on(p.a.send(&p.fb, file("y", 1)));
    assert!(matches!(again, Err(Error::Rejected(RejectReason::Blocked))));
    p.b.unblock(&p.fa).unwrap();
    block_on(p.a.send(&p.fb, file("z", 1))).unwrap();
    assert_eq!(p.b.state().pending.len(), 1);
}

#[test]
fn clipboard_auto_sync_respects_both_switches() {
    let p = pair();
    // Auto-sync needs trust on both sides: A to turn on sending, B to accept it.
    assert!(p.a.set_auto_sync(&p.fb, true, false).is_err());
    p.a.confirm_trust(&p.fb).unwrap();
    p.b.confirm_trust(&p.fa).unwrap();
    p.a.set_auto_sync(&p.fb, true, false).unwrap();

    // B has not turned on auto-receive: history only.
    assert_eq!(block_on(p.a.local_copy("build 2418")), vec![p.fb]);
    assert_eq!(p.b_probe.pasteboard.text(), None);
    assert!(matches!(
        &p.b.state().history[0].kind,
        HistoryKind::Text(t) if t == "build 2418"
    ));

    p.b.set_auto_sync(&p.fa, false, true).unwrap();
    block_on(p.a.local_copy("build 2419"));
    assert_eq!(p.b_probe.pasteboard.text().as_deref(), Some("build 2419"));

    // Untrusting turns both switches off.
    p.a.untrust(&p.fb).unwrap();
    assert!(block_on(p.a.local_copy("secret")).is_empty());
    assert_eq!(p.a_probe.pasteboard.text(), None);
}

#[test]
fn duplicate_aliases_get_a_fingerprint_suffix() {
    let (me, _) = memory_node(Fingerprint([0; 32]));
    let (x, _) = memory_node(Fingerprint([0xab; 32]));
    let (y, _) = memory_node(Fingerprint([0xcd; 32]));
    let net = FakeNetwork::new();
    net.introduce(&me, &x, "Mac", PeerKind::Native);
    net.introduce(&me, &y, "Mac", PeerKind::Native);
    let names: Vec<_> = me
        .state()
        .peers
        .into_iter()
        .map(|v| v.display_name)
        .collect();
    assert_eq!(names, vec!["Mac ABAB", "Mac CDCD"]);
}

#[test]
fn offline_sends_are_queued_and_flushed_when_the_peer_returns() {
    let p = pair();
    let dir = std::env::temp_dir().join(format!("lobbit-queue-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let kept = dir.join("kept.txt");
    let gone = dir.join("gone.txt");
    std::fs::write(&kept, b"k").unwrap();
    std::fs::write(&gone, b"g").unwrap();
    let as_content = |path: &std::path::Path| {
        Content::File(FileContent {
            name: path.file_name().unwrap().to_string_lossy().into(),
            size: 1,
            path: path.to_path_buf(),
        })
    };

    p.a.peer_lost(&p.fb);
    assert_eq!(
        block_on(p.a.send(&p.fb, as_content(&kept))).unwrap(),
        SendOutcome::Queued
    );
    block_on(p.a.send(&p.fb, as_content(&gone))).unwrap();
    block_on(p.a.send(&p.fb, Content::Text("later".into()))).unwrap();
    assert_eq!(p.a.state().queued.len(), 3);

    std::fs::remove_file(&gone).unwrap();
    FakeNetwork::new().link(&p.a, "MacBook", &p.b, "VM");
    block_on(p.a.flush(&p.fb));

    assert!(p.a.state().queued.is_empty());
    let pending: Vec<_> =
        p.b.state()
            .pending
            .into_iter()
            .map(|v| v.item.content)
            .collect();
    assert_eq!(pending.len(), 2, "the kept file and the text arrive");
    assert!(matches!(
        &p.a_probe.presenter.notices()[..],
        [Notice::SendFailed { name, .. }] if name == "gone.txt"
    ));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn queue_expires() {
    let p = pair();
    p.a.peer_lost(&p.fb);
    block_on(p.a.send(&p.fb, Content::Text("old".into()))).unwrap();
    p.a.expire_queue(std::time::Duration::ZERO);
    assert!(p.a.state().queued.is_empty());
    assert_eq!(p.a_probe.presenter.notices().len(), 1);
}

#[test]
fn duplicate_identity_is_reported_once() {
    let p = pair();
    p.a.identity_conflict(&p.fb);
    p.a.identity_conflict(&p.fb);
    assert_eq!(
        p.a_probe.presenter.notices(),
        vec![Notice::DuplicateIdentity { peer: p.fb }]
    );
    assert_eq!(p.a.state().conflicts, vec![p.fb]);
}

#[test]
fn precheck_refuses_blocked_senders_before_any_bytes_move() {
    let p = pair();
    let content = file("big", 1);
    assert!(p.b.precheck(&p.fa, &content, Origin::Manual).is_ok());
    p.b.block(&p.fa).unwrap();
    assert!(matches!(
        p.b.precheck(&p.fa, &content, Origin::Manual),
        Err(Error::Rejected(RejectReason::Blocked))
    ));
}

#[test]
fn accepting_content_from_an_unknown_sender_works() {
    let (b, probe) = memory_node(Fingerprint([2; 32]));
    let stranger = Fingerprint([9; 32]);
    b.receive(IncomingItem {
        sender: stranger,
        content: Content::Text("hi".into()),
        origin: Origin::Manual,
    })
    .unwrap();
    let id = b.state().pending[0].id;
    b.accept(id).unwrap();
    assert_eq!(probe.pasteboard.text().as_deref(), Some("hi"));
}

#[test]
fn a_failed_accept_keeps_the_item_pending() {
    struct Broken;
    impl Inbox for Broken {
        fn land(&self, _file: FileContent, _quarantine: bool) -> Result<std::path::PathBuf> {
            Err(Error::Io(std::io::Error::from_raw_os_error(1)))
        }
    }
    let node = Node::new(
        Fingerprint([2; 32]),
        Parts {
            policy: Box::new(DefaultPolicy::default()),
            inbox: Box::new(Broken),
            pending: Box::new(MemoryPending::default()),
            history: Box::new(MemoryHistory::default()),
            registry: Box::new(MemoryRegistry::default()),
            outbox: Box::new(MemoryOutbox::default()),
            pasteboard: Box::new(NullPasteboard),
            presenter: Box::new(NullPresenter),
        },
    );
    node.receive(IncomingItem {
        sender: Fingerprint([9; 32]),
        content: file("a.txt", 1),
        origin: Origin::Manual,
    })
    .unwrap();
    let id = node.state().pending[0].id;
    assert!(node.accept(id).is_err());
    let pending = node.state().pending;
    assert_eq!(pending.len(), 1, "still pending after the failure");
    assert!(matches!(&pending[0].item.content, Content::File(f) if f.name == "a.txt"));
}

struct NullPasteboard;
impl Pasteboard for NullPasteboard {
    fn write_text(&self, _text: &str) -> Result<()> {
        Ok(())
    }
}

struct NullPresenter;
impl Presenter for NullPresenter {
    fn render(&self, _state: IslandState) {}
    fn show_short_code(&self, _peer: Fingerprint, _code: ShortCode) {}
    fn notice(&self, _notice: Notice) {}
}
