//! Scripted peer for the UI end-to-end tests.
//!
//! Usage: `lobbit-e2e-peer [host:port]` (default `127.0.0.1:53399`, the app's e2e port).
//!
//! 1. Adds the app by address until it answers (as a device named "E2E Peer").
//! 2. Sends `hello.txt` once.
//! 3. Sends `e2e-text-<n>` every two seconds. While the app does not trust this peer the texts
//!    wait in Pending (and are refused once Pending is full); after the UI test trusts the
//!    peer, they go straight to the app's pasteboard, which the test checks.

use std::{sync::Arc, time::Duration};

use lobbit_core::*;
use lobbit_net::{Config, Identity, Runtime, Shell};

struct Quiet;

impl Presenter for Quiet {
    fn render(&self, _state: IslandState) {}
    fn show_short_code(&self, _peer: Fingerprint, code: ShortCode) {
        println!("short code requested: {code}");
    }
    fn notice(&self, notice: Notice) {
        println!("notice: {notice:?}");
    }
}

impl Pasteboard for Quiet {
    fn write_text(&self, _text: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::main]
async fn main() {
    let target = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:53399".into());
    let (host, port) = target.rsplit_once(':').expect("host:port");
    let port: u16 = port.parse().expect("port");

    let dir = std::env::temp_dir().join(format!("lobbit-e2e-peer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let rt: Arc<Runtime> = Runtime::start(
        Config {
            alias: "E2E Peer".into(),
            device_model: "e2e".into(),
            identity: Identity::generate().unwrap(),
            storage_key: lobbit_store::generate_key(),
            data_dir: dir.join("data"),
            inbox_dir: dir.join("inbox"),
            pending_dir: dir.join("pending"),
            port: 0,
            multicast: false,
        },
        Shell {
            presenter: Box::new(Quiet),
            pasteboard: Box::new(Quiet),
        },
    )
    .await
    .expect("runtime");
    println!(
        "peer {} listening on {}",
        rt.fingerprint().short(),
        rt.port()
    );

    let app = loop {
        match rt.add_address(host, port).await {
            Ok(fp) => break fp,
            Err(e) => {
                println!("waiting for the app: {e}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    };
    println!("connected to {}", app.short());

    let file = dir.join("hello.txt");
    std::fs::write(&file, b"hello from the e2e peer\n").unwrap();
    let content = Content::File(FileContent {
        name: "hello.txt".into(),
        size: 24,
        path: file,
    });
    println!("send hello.txt: {:?}", rt.node().send(&app, content).await);

    let mut n: u64 = 0;
    loop {
        n += 1;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let text = format!("e2e-text-{n}");
        let result = rt.node().send(&app, Content::Text(text.clone())).await;
        println!("send {text}: {result:?}");
    }
}
