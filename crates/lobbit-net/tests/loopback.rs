//! Two runtimes on one machine, talking over loopback with real TLS and HTTP.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use lobbit_core::*;
use lobbit_net::{Config, Identity, Runtime, Shell};

#[derive(Default)]
struct Screen {
    state: Mutex<IslandState>,
    codes: Mutex<Vec<(Fingerprint, ShortCode)>>,
    pasteboard: Mutex<Option<String>>,
}

struct P(Arc<Screen>);
impl Presenter for P {
    fn render(&self, state: IslandState) {
        *self.0.state.lock().unwrap() = state;
    }
    fn show_short_code(&self, peer: Fingerprint, code: ShortCode) {
        self.0.codes.lock().unwrap().push((peer, code));
    }
    fn notice(&self, _notice: Notice) {}
}

struct B(Arc<Screen>);
impl Pasteboard for B {
    fn write_text(&self, text: &str) -> Result<()> {
        *self.0.pasteboard.lock().unwrap() = Some(text.to_owned());
        Ok(())
    }
}

struct Device {
    rt: Arc<Runtime>,
    screen: Arc<Screen>,
    inbox: PathBuf,
    _dir: tempfile::TempDir,
}

async fn device(alias: &str) -> Device {
    let dir = tempfile::tempdir().unwrap();
    let screen = Arc::new(Screen::default());
    let inbox = dir.path().join("Downloads/Lobbit");
    let rt = Runtime::start(
        Config {
            alias: alias.into(),
            device_model: "Test".into(),
            identity: Identity::generate().unwrap(),
            storage_key: lobbit_store::generate_key(),
            data_dir: dir.path().join("data"),
            inbox_dir: inbox.clone(),
            pending_dir: dir.path().join("pending"),
            port: 0,
            multicast: false,
        },
        Shell {
            presenter: Box::new(P(screen.clone())),
            pasteboard: Box::new(B(screen.clone())),
        },
    )
    .await
    .unwrap();
    Device {
        rt,
        screen,
        inbox,
        _dir: dir,
    }
}

async fn eventually(mut check: impl FnMut() -> bool) {
    for _ in 0..100 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("condition not met in time");
}

/// `a` adds `b` by address; `b` learns about `a` from the register request.
async fn connect(a: &Device, b: &Device) {
    let fb = a.rt.add_address("127.0.0.1", b.rt.port()).await.unwrap();
    assert_eq!(fb, b.rt.fingerprint());
    let fa = a.rt.fingerprint();
    eventually(|| {
        b.rt.node()
            .state()
            .peers
            .iter()
            .any(|p| p.record.fingerprint == fa)
    })
    .await;
}

#[tokio::test]
async fn files_wait_in_pending_and_land_in_the_inbox() {
    let a = device("MacBook").await;
    let b = device("VM").await;
    connect(&a, &b).await;
    let (fa, fb) = (a.rt.fingerprint(), b.rt.fingerprint());

    let src = a._dir.path().join("report.pdf");
    std::fs::write(&src, b"%PDF-1.7 test").unwrap();
    let outcome =
        a.rt.node()
            .send(
                &fb,
                Content::File(FileContent {
                    name: "report.pdf".into(),
                    size: 13,
                    path: src,
                }),
            )
            .await
            .unwrap();
    assert_eq!(outcome, SendOutcome::Delivered);

    let pending = b.rt.node().state().pending;
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].item.sender, fa,
        "sender identity comes from the client certificate"
    );
    assert!(!b.inbox.join("report.pdf").exists());

    b.rt.node().accept(pending[0].id).unwrap();
    assert_eq!(
        std::fs::read(b.inbox.join("report.pdf")).unwrap(),
        b"%PDF-1.7 test"
    );
}

#[tokio::test]
async fn trusted_text_goes_to_the_pasteboard_and_folders_keep_their_structure() {
    let a = device("MacBook").await;
    let b = device("Mac mini").await;
    connect(&a, &b).await;
    let (fa, fb) = (a.rt.fingerprint(), b.rt.fingerprint());
    b.rt.node().confirm_trust(&fa).unwrap();

    a.rt.node()
        .send(&fb, Content::Text("build 2418".into()))
        .await
        .unwrap();
    assert_eq!(
        b.screen.pasteboard.lock().unwrap().as_deref(),
        Some("build 2418")
    );

    let big = "x".repeat(20 * 1024);
    a.rt.node().send(&fb, Content::Text(big)).await.unwrap();
    assert!(
        b.inbox.join("message.txt").exists(),
        "large text arrives as a file"
    );

    let folder = a._dir.path().join("photos");
    std::fs::create_dir_all(folder.join("2026")).unwrap();
    std::fs::write(folder.join("a.jpg"), b"a").unwrap();
    std::fs::write(folder.join("2026/b.jpg"), b"b").unwrap();
    a.rt.node()
        .send(
            &fb,
            Content::File(FileContent {
                name: "photos".into(),
                size: 0,
                path: folder,
            }),
        )
        .await
        .unwrap();
    assert!(b.inbox.join("photos/a.jpg").exists());
    assert!(b.inbox.join("photos/2026/b.jpg").exists());
}

#[tokio::test]
async fn short_code_appears_on_the_other_screen() {
    let a = device("MacBook").await;
    let b = device("VM").await;
    connect(&a, &b).await;
    let code =
        a.rt.node()
            .begin_trust(&b.rt.fingerprint())
            .await
            .unwrap()
            .expect("native peer");
    assert_eq!(
        *b.screen.codes.lock().unwrap(),
        vec![(a.rt.fingerprint(), code)]
    );
}

#[tokio::test]
async fn blocked_sender_is_refused_and_auto_sync_needs_trust() {
    let a = device("MacBook").await;
    let b = device("VM").await;
    connect(&a, &b).await;
    let (fa, fb) = (a.rt.fingerprint(), b.rt.fingerprint());

    // Auto-sync from an untrusted sender is refused by the receiver.
    a.rt.node().confirm_trust(&fb).unwrap();
    a.rt.node().set_auto_sync(&fb, true, false).unwrap();
    assert!(a.rt.node().local_copy("secret").await.is_empty());
    assert!(b.rt.node().state().pending.is_empty());

    b.rt.node().confirm_trust(&fa).unwrap();
    b.rt.node().set_auto_sync(&fa, false, true).unwrap();
    assert_eq!(a.rt.node().local_copy("synced").await, vec![fb]);
    assert_eq!(
        b.screen.pasteboard.lock().unwrap().as_deref(),
        Some("synced")
    );

    b.rt.node().block(&fa).unwrap();
    let err = a.rt.node().send(&fb, Content::Text("hi".into())).await;
    assert!(matches!(err, Err(Error::Rejected(_))));
}

#[tokio::test]
async fn a_peer_cannot_claim_another_fingerprint() {
    let a = device("MacBook").await;
    let b = device("VM").await;
    connect(&a, &b).await;
    // Sending with a pinned fingerprint that is not b's fails the TLS handshake.
    let wrong = Fingerprint([0xee; 32]);
    let resp = lobbit_net::client::request(
        &Identity::generate().unwrap(),
        std::net::SocketAddr::from(([127, 0, 0, 1], b.rt.port())),
        Some(wrong),
        http::Method::GET,
        lobbit_net::dto::path::INFO,
        lobbit_net::client::bytes_body(Vec::new()),
        Duration::from_secs(5),
    )
    .await;
    assert!(resp.is_err());
}

/// Needs a network interface with multicast. Run with `--ignored`.
#[tokio::test]
#[ignore]
async fn multicast_discovery_finds_the_other_device() {
    let mk = |alias: &'static str| async move {
        let dir = tempfile::tempdir().unwrap();
        let screen = Arc::new(Screen::default());
        let rt = Runtime::start(
            Config {
                alias: alias.into(),
                device_model: "Test".into(),
                identity: Identity::generate().unwrap(),
                storage_key: lobbit_store::generate_key(),
                data_dir: dir.path().join("data"),
                inbox_dir: dir.path().join("inbox"),
                pending_dir: dir.path().join("pending"),
                port: 0,
                multicast: true,
            },
            Shell {
                presenter: Box::new(P(screen.clone())),
                pasteboard: Box::new(B(screen.clone())),
            },
        )
        .await
        .unwrap();
        (rt, dir)
    };
    let (a, _da) = mk("A").await;
    let (b, _db) = mk("B").await;
    let fb = b.fingerprint();
    eventually(|| {
        a.node()
            .state()
            .peers
            .iter()
            .any(|p| p.record.fingerprint == fb && p.online && p.record.kind == PeerKind::Native)
    })
    .await;
}
