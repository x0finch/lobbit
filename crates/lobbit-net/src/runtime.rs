//! Drives one node: HTTPS server, multicast discovery, manual addresses, liveness and expiry.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use http::{Method, StatusCode};
use lobbit_core::{
    DefaultPolicy, Fingerprint, Node, Parts, Pasteboard, PeerAnnouncement, PeerKind, PeerRegistry,
    Presenter, Via,
};
use lobbit_store::{FileHistory, FileOutbox, FileRegistry, FsInbox, FsPending, Key};
use rand::{distributions::Alphanumeric, Rng};
use tokio::{
    net::{TcpListener, UdpSocket},
    sync::mpsc,
    task::JoinHandle,
};

use crate::{
    client,
    dto::*,
    identity::Identity,
    peer::NetPeer,
    server::{self, Hint, ServerState},
    tls,
};

const ANNOUNCE_EVERY: Duration = Duration::from_secs(30);
const PROBE_EVERY: Duration = Duration::from_secs(30);
const LOST_AFTER: Duration = Duration::from_secs(100);
const CONFLICT_WINDOW: Duration = Duration::from_secs(60);
const PENDING_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const QUEUE_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub struct Config {
    pub alias: String,
    pub device_model: String,
    pub identity: Identity,
    pub storage_key: Key,
    /// App data: registry, history, outbox, manual addresses.
    pub data_dir: PathBuf,
    /// Where landed files go. Private to the app; users drag files out of the island.
    pub inbox_dir: PathBuf,
    /// Private staging area for incoming files; cleared on start.
    pub pending_dir: PathBuf,
    /// TCP port. 53317 is LocalSend's; if it is taken, any free port is used. 0 means any.
    pub port: u16,
    /// Join LAN multicast discovery. Off in tests.
    pub multicast: bool,
}

pub struct Shell {
    pub presenter: Box<dyn Presenter>,
    pub pasteboard: Box<dyn Pasteboard>,
}

struct Seen {
    addr: SocketAddr,
    instance: Option<String>,
    last: Instant,
    online: bool,
}

pub struct Runtime {
    node: Arc<Node>,
    identity: Arc<Identity>,
    me: Arc<dyn Fn() -> DeviceInfo + Send + Sync>,
    instance: String,
    port: u16,
    added_only: AtomicBool,
    registry_view: Arc<FileRegistry>,
    seen: Mutex<HashMap<Fingerprint, Seen>>,
    manual: Mutex<Vec<SocketAddr>>,
    manual_file: PathBuf,
    udp: Option<Arc<UdpSocket>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

/// Lets the node own the registry while the runtime can still read it.
struct SharedRegistry(Arc<FileRegistry>);

impl PeerRegistry for SharedRegistry {
    fn get(&self, fp: &Fingerprint) -> Option<lobbit_core::PeerRecord> {
        self.0.get(fp)
    }
    fn put(&self, record: lobbit_core::PeerRecord) -> lobbit_core::Result<()> {
        self.0.put(record)
    }
    fn all(&self) -> Vec<lobbit_core::PeerRecord> {
        self.0.all()
    }
}

fn ipv4_interfaces() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
            _ => None,
        })
        .collect()
}

fn multicast_socket() -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, DEFAULT_PORT)).into())?;
    let mut joined = false;
    for iface in ipv4_interfaces() {
        joined |= socket.join_multicast_v4(&MULTICAST_ADDR, &iface).is_ok();
    }
    if !joined {
        socket.join_multicast_v4(&MULTICAST_ADDR, &Ipv4Addr::UNSPECIFIED)?;
    }
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

/// Send one datagram to the multicast group on every interface.
fn multicast_send(payload: &[u8]) {
    use socket2::{Domain, Protocol, Socket, Type};
    let target: SocketAddr = (MULTICAST_ADDR, DEFAULT_PORT).into();
    let mut ifaces = ipv4_interfaces();
    if ifaces.is_empty() {
        ifaces.push(Ipv4Addr::UNSPECIFIED);
    }
    for iface in ifaces {
        if let Ok(s) = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) {
            let _ = s.set_multicast_if_v4(&iface);
            let _ = s.set_multicast_ttl_v4(1);
            let _ = s.send_to(payload, &target.into());
        }
    }
}

impl Runtime {
    pub async fn start(config: Config, shell: Shell) -> std::io::Result<Arc<Self>> {
        std::fs::create_dir_all(&config.data_dir)?;
        let key = config.storage_key;
        let registry = Arc::new(FileRegistry::open(config.data_dir.join("peers.bin"), &key));
        let pending = FsPending::open(&config.pending_dir)?;
        let staging = pending.dir().to_path_buf();
        let fingerprint = config.identity.fingerprint();
        let parts = Parts {
            policy: Box::new(DefaultPolicy::default()),
            inbox: Box::new(FsInbox::new(&config.inbox_dir)),
            pending: Box::new(pending),
            history: Box::new(FileHistory::open(config.data_dir.join("history.bin"), &key)),
            registry: Box::new(SharedRegistry(registry.clone())),
            outbox: Box::new(FileOutbox::open(config.data_dir.join("outbox.bin"), &key)),
            pasteboard: shell.pasteboard,
            presenter: shell.presenter,
        };
        let node = Arc::new(Node::new(fingerprint, parts));

        let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, config.port)).await {
            Ok(l) => l,
            Err(_) if config.port != 0 => TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?,
            Err(e) => return Err(e),
        };
        let port = listener.local_addr()?.port();

        let instance: String = rand::thread_rng()
            .sample_iter(&Alphanumeric)
            .take(16)
            .map(char::from)
            .collect();
        let me: Arc<dyn Fn() -> DeviceInfo + Send + Sync> = {
            let alias = config.alias.clone();
            let model = config.device_model.clone();
            let hex = fingerprint.to_hex();
            let instance = instance.clone();
            Arc::new(move || DeviceInfo {
                alias: alias.clone(),
                version: PROTOCOL_VERSION.into(),
                device_model: Some(model.clone()),
                device_type: Some("desktop".into()),
                fingerprint: hex.clone(),
                port: Some(port),
                protocol: Some("https".into()),
                download: false,
                announce: None,
                lobbit: Some(LobbitInfo {
                    v: 1,
                    instance: instance.clone(),
                }),
            })
        };

        let identity = Arc::new(config.identity);
        let tls = tls::server_config(&identity).map_err(std::io::Error::other)?;
        let (hint_tx, mut hint_rx) = mpsc::unbounded_channel::<Hint>();
        let state = ServerState::new(node.clone(), me.clone(), staging, hint_tx.clone());

        let udp = if config.multicast {
            Some(Arc::new(multicast_socket()?))
        } else {
            None
        };

        let manual_file = config.data_dir.join("manual-addresses.json");
        let manual: Vec<SocketAddr> = std::fs::read(&manual_file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();

        let rt = Arc::new(Self {
            node: node.clone(),
            identity,
            me,
            instance,
            port,
            added_only: AtomicBool::new(false),
            registry_view: registry,
            seen: Mutex::new(HashMap::new()),
            manual: Mutex::new(manual),
            manual_file,
            udp,
            tasks: Mutex::new(Vec::new()),
        });

        let mut tasks = Vec::new();
        tasks.push(tokio::spawn(server::serve(
            listener,
            tls,
            server::router(state),
        )));
        {
            let rt = rt.clone();
            tasks.push(tokio::spawn(async move {
                while let Some(hint) = hint_rx.recv().await {
                    rt.clone().handle_hint(hint, Via::Lan);
                }
            }));
        }
        if let Some(udp) = rt.udp.clone() {
            let rt2 = rt.clone();
            tasks.push(tokio::spawn(async move { rt2.listen(udp, hint_tx).await }));
            let rt3 = rt.clone();
            tasks.push(tokio::spawn(async move {
                let mut tick = tokio::time::interval(ANNOUNCE_EVERY);
                loop {
                    tick.tick().await;
                    rt3.announce();
                }
            }));
        }
        {
            let rt = rt.clone();
            tasks.push(tokio::spawn(async move {
                let mut tick = tokio::time::interval(PROBE_EVERY);
                loop {
                    tick.tick().await;
                    let addrs = rt.manual.lock().unwrap().clone();
                    for addr in addrs {
                        let _ = rt.probe(addr).await;
                    }
                }
            }));
        }
        {
            let rt = rt.clone();
            tasks.push(tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs(15));
                let mut n: u64 = 0;
                loop {
                    tick.tick().await;
                    rt.sweep();
                    if n % 40 == 0 {
                        rt.node.expire_pending(PENDING_MAX_AGE);
                        rt.node.expire_queue(QUEUE_MAX_AGE);
                    }
                    n += 1;
                }
            }));
        }
        *rt.tasks.lock().unwrap() = tasks;
        Ok(rt)
    }

    pub fn node(&self) -> &Arc<Node> {
        &self.node
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn fingerprint(&self) -> Fingerprint {
        self.identity.fingerprint()
    }

    pub fn added_only(&self) -> bool {
        self.added_only.load(Ordering::Relaxed)
    }

    /// Visibility switch: when on, do not announce, and only answer devices already added.
    pub fn set_added_only(&self, on: bool) {
        self.added_only.store(on, Ordering::Relaxed);
        if !on {
            self.announce();
        }
    }

    pub fn stop(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }

    /// Add a device by address (e.g. a Tailscale IP) and remember it.
    pub async fn add_address(
        self: &Arc<Self>,
        host: &str,
        port: u16,
    ) -> Result<Fingerprint, String> {
        let addr = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| e.to_string())?
            .next()
            .ok_or_else(|| "no address".to_string())?;
        let fp = self.probe(addr).await?;
        let mut manual = self.manual.lock().unwrap();
        if !manual.contains(&addr) {
            manual.push(addr);
            let _ = std::fs::write(
                &self.manual_file,
                serde_json::to_vec(&*manual).unwrap_or_default(),
            );
        }
        Ok(fp)
    }

    async fn probe(self: &Arc<Self>, addr: SocketAddr) -> Result<Fingerprint, String> {
        let body = client::json_body(&(self.me)());
        let resp = client::request(
            &self.identity,
            addr,
            None,
            Method::POST,
            path::REGISTER,
            body,
            Duration::from_secs(10),
        )
        .await
        .map_err(|e| e.to_string())?;
        if resp.status != StatusCode::OK {
            return Err(format!("unexpected status {}", resp.status));
        }
        let info: DeviceInfo = serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
        // The certificate decides; a peer claiming another fingerprint is refused.
        if Fingerprint::from_hex(&info.fingerprint) != Some(resp.server) {
            return Err("fingerprint does not match certificate".into());
        }
        let mut info = info;
        info.port = Some(addr.port());
        self.clone().handle_hint(
            Hint {
                info,
                ip: addr.ip(),
                proven: Some(resp.server),
            },
            Via::Manual,
        );
        Ok(resp.server)
    }

    fn announce(&self) {
        if self.udp.is_none() || self.added_only() {
            return;
        }
        let mut info = (self.me)();
        info.announce = Some(true);
        if let Ok(payload) = serde_json::to_vec(&info) {
            multicast_send(&payload);
        }
    }

    fn is_added(&self, fp: &Fingerprint) -> bool {
        self.registry_view.get(fp).is_some_and(|r| r.added)
    }

    async fn listen(self: Arc<Self>, udp: Arc<UdpSocket>, hints: mpsc::UnboundedSender<Hint>) {
        self.announce();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let Ok((n, from)) = udp.recv_from(&mut buf).await else {
                continue;
            };
            let Ok(info) = serde_json::from_slice::<DeviceInfo>(&buf[..n]) else {
                continue;
            };
            let Some(fp) = Fingerprint::from_hex(&info.fingerprint) else {
                continue; // plain-HTTP LocalSend devices are not supported
            };
            if self.added_only() && !self.is_added(&fp) && fp != self.fingerprint() {
                continue;
            }
            if info.announce == Some(true) && fp != self.fingerprint() {
                let rt = self.clone();
                let ip = from.ip();
                let port = info.port.unwrap_or(DEFAULT_PORT);
                let hints = hints.clone();
                tokio::spawn(async move { rt.answer(ip, port, fp, hints).await });
            }
            let _ = hints.send(Hint {
                info,
                ip: from.ip(),
                proven: None,
            });
        }
    }

    /// Answer an announcement with a register request, falling back to a UDP reply.
    async fn answer(
        self: Arc<Self>,
        ip: IpAddr,
        port: u16,
        fp: Fingerprint,
        hints: mpsc::UnboundedSender<Hint>,
    ) {
        let body = client::json_body(&(self.me)());
        let resp = client::request(
            &self.identity,
            SocketAddr::new(ip, port),
            Some(fp),
            Method::POST,
            path::REGISTER,
            body,
            Duration::from_secs(5),
        )
        .await;
        match resp {
            Ok(resp) if resp.status == StatusCode::OK => {
                if let Ok(mut info) = serde_json::from_slice::<DeviceInfo>(&resp.body) {
                    info.port = Some(port);
                    let _ = hints.send(Hint {
                        info,
                        ip,
                        proven: Some(resp.server),
                    });
                }
            }
            _ => {
                let mut info = (self.me)();
                info.announce = Some(false);
                if let Ok(payload) = serde_json::to_vec(&info) {
                    multicast_send(&payload);
                }
            }
        }
    }

    fn handle_hint(self: Arc<Self>, hint: Hint, via: Via) {
        let Some(fp) = hint
            .proven
            .or_else(|| Fingerprint::from_hex(&hint.info.fingerprint))
        else {
            return;
        };
        let instance = hint.info.lobbit.as_ref().map(|l| l.instance.clone());
        if fp == self.fingerprint() {
            // Our own key, from another process: this machine was cloned.
            if instance.is_some() && instance.as_deref() != Some(self.instance.as_str()) {
                self.node.identity_conflict(&fp);
            }
            return;
        }
        if hint.info.protocol.as_deref().is_some_and(|p| p != "https") {
            return;
        }
        let addr = SocketAddr::new(hint.ip, hint.info.port.unwrap_or(DEFAULT_PORT));
        let via = if self.manual.lock().unwrap().contains(&addr) {
            Via::Manual
        } else {
            via
        };
        let came_back = {
            let mut seen = self.seen.lock().unwrap();
            let now = Instant::now();
            let came_back = match seen.get(&fp) {
                Some(prev) => {
                    let clash = prev.addr != addr
                        && prev.instance.is_some()
                        && instance.is_some()
                        && prev.instance != instance
                        && now.duration_since(prev.last) < CONFLICT_WINDOW;
                    if clash {
                        self.node.identity_conflict(&fp);
                    }
                    !prev.online
                }
                None => true,
            };
            seen.insert(
                fp,
                Seen {
                    addr,
                    instance: instance.clone(),
                    last: now,
                    online: true,
                },
            );
            came_back
        };
        let kind = if hint.info.lobbit.is_some() {
            PeerKind::Native
        } else {
            PeerKind::LocalSend
        };
        let ann = PeerAnnouncement {
            fingerprint: fp,
            alias: hint.info.alias.clone(),
            kind,
            address: addr,
            via,
        };
        let peer = Arc::new(NetPeer {
            identity: self.identity.clone(),
            me: self.me.clone(),
            fingerprint: fp,
            kind,
            addr,
        });
        if self.node.peer_seen(&ann, peer).is_ok() && came_back {
            let node = self.node.clone();
            tokio::spawn(async move { node.flush(&fp).await });
        }
    }

    fn sweep(&self) {
        let now = Instant::now();
        let mut lost = Vec::new();
        for (fp, s) in self.seen.lock().unwrap().iter_mut() {
            if s.online && now.duration_since(s.last) > LOST_AFTER {
                s.online = false;
                lost.push(*fp);
            }
        }
        for fp in lost {
            self.node.peer_lost(&fp);
        }
    }
}
