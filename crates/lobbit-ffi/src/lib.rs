//! UniFFI surface for the Swift shell. The shell draws the island and bridges system APIs;
//! everything else stays in Rust.

use std::{path::PathBuf, sync::Arc, time::UNIX_EPOCH};

use lobbit_core::{
    Content, Direction, FileContent, Fingerprint, HistoryKind, IslandState, Notice, Pasteboard,
    PeerKind, Presenter, SendOutcome, ShortCode, Trust,
};
use lobbit_net::{Config, Identity, Runtime, Shell};

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    #[error("{message}")]
    Failed { message: String },
}

impl FfiError {
    fn from(e: impl std::fmt::Display) -> Self {
        FfiError::Failed {
            message: e.to_string(),
        }
    }
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiConfig {
    pub alias: String,
    pub device_model: String,
    pub identity_pem: String,
    pub storage_key: Vec<u8>,
    pub data_dir: String,
    pub inbox_dir: String,
    pub pending_dir: String,
    pub port: u16,
    pub multicast: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiPeer {
    pub fingerprint: String,
    pub name: String,
    pub is_native: bool,
    /// "untrusted", "trusted" or "blocked".
    pub trust: String,
    pub online: bool,
    /// "LAN", "Added by address", or empty if not seen yet.
    pub connection: String,
    pub auto_send: bool,
    pub auto_receive: bool,
    pub can_auto_sync: bool,
    pub conflict: bool,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiPending {
    pub id: u64,
    pub sender_name: String,
    pub sender: String,
    pub is_file: bool,
    pub label: String,
    pub size: u64,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiHistory {
    pub incoming: bool,
    pub peer_name: String,
    pub is_file: bool,
    /// File name, or the text itself.
    pub text: String,
    /// Path of the file; empty for text.
    pub path: String,
    pub at_unix: i64,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiQueued {
    pub peer_name: String,
    pub label: String,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiState {
    pub me_name: String,
    pub me_fingerprint: String,
    pub visible_to_all: bool,
    pub self_conflict: bool,
    pub peers: Vec<FfiPeer>,
    pub pending: Vec<FfiPending>,
    pub files: Vec<FfiHistory>,
    pub clips: Vec<FfiHistory>,
    pub queued: Vec<FfiQueued>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiDiscovery {
    pub port: u16,
    pub preferred_port: u16,
    pub multicast: bool,
    pub visible_to_all: bool,
    /// "en0 192.168.1.5"
    pub interfaces: Vec<String>,
    /// "macOS VM (192.168.64.3) 4s ago"
    pub heard: Vec<String>,
}

/// Implemented in Swift. Calls arrive on background threads.
#[uniffi::export(with_foreign)]
pub trait ShellDelegate: Send + Sync {
    fn render(&self, state: FfiState);
    /// A peer is confirming trust with this device: show the code on the island.
    fn show_short_code(&self, peer_name: String, code: String);
    fn notice(&self, message: String);
    /// Write text to the system pasteboard. Returns false if it failed.
    fn write_text(&self, text: String) -> bool;
}

struct Info {
    alias: String,
    me: Fingerprint,
    added_only: std::sync::atomic::AtomicBool,
}

struct PresenterBridge {
    delegate: Arc<dyn ShellDelegate>,
    info: Arc<Info>,
}

fn name_of(state: &IslandState, fp: &Fingerprint) -> String {
    state
        .peers
        .iter()
        .find(|p| p.record.fingerprint == *fp)
        .map(|p| p.display_name.clone())
        .unwrap_or_else(|| format!("Unknown device {}", fp.short()))
}

fn convert(state: &IslandState, info: &Info) -> FfiState {
    let peers = state
        .peers
        .iter()
        .map(|p| FfiPeer {
            fingerprint: p.record.fingerprint.to_hex(),
            name: p.display_name.clone(),
            is_native: p.record.kind == PeerKind::Native,
            trust: match p.record.trust {
                Trust::Untrusted => "untrusted",
                Trust::Trusted => "trusted",
                Trust::Blocked => "blocked",
            }
            .into(),
            online: p.online,
            connection: match p.via {
                Some(lobbit_core::Via::Lan) => "LAN".into(),
                Some(lobbit_core::Via::Manual) => "Added by address".into(),
                None => String::new(),
            },
            auto_send: p.record.auto_send,
            auto_receive: p.record.auto_receive,
            can_auto_sync: p.record.can_auto_sync(),
            conflict: state.conflicts.contains(&p.record.fingerprint),
        })
        .collect();
    let pending = state
        .pending
        .iter()
        .map(|v| FfiPending {
            id: v.id.0,
            sender_name: name_of(state, &v.item.sender),
            sender: v.item.sender.to_hex(),
            is_file: matches!(v.item.content, Content::File(_)),
            label: v.item.content.label().to_owned(),
            size: match &v.item.content {
                Content::File(f) => f.size,
                Content::Text(t) => t.len() as u64,
            },
        })
        .collect();
    let (mut files, mut clips) = (Vec::new(), Vec::new());
    for e in &state.history {
        let at_unix =
            e.at.duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
        let incoming = e.direction == Direction::Incoming;
        let peer_name = name_of(state, &e.peer);
        match &e.kind {
            HistoryKind::File { name, path } => files.push(FfiHistory {
                incoming,
                peer_name,
                is_file: true,
                text: name.clone(),
                path: path.to_string_lossy().into_owned(),
                at_unix,
            }),
            HistoryKind::Text(t) => clips.push(FfiHistory {
                incoming,
                peer_name,
                is_file: false,
                text: t.clone(),
                path: String::new(),
                at_unix,
            }),
        }
    }
    FfiState {
        me_name: info.alias.clone(),
        me_fingerprint: info.me.to_hex(),
        visible_to_all: !info.added_only.load(std::sync::atomic::Ordering::Relaxed),
        self_conflict: state.conflicts.contains(&info.me),
        peers,
        pending,
        files,
        clips,
        queued: state
            .queued
            .iter()
            .map(|q| FfiQueued {
                peer_name: name_of(state, &q.to),
                label: q.content.label().to_owned(),
            })
            .collect(),
    }
}

impl Presenter for PresenterBridge {
    fn render(&self, state: IslandState) {
        self.delegate.render(convert(&state, &self.info));
    }

    fn show_short_code(&self, peer: Fingerprint, code: ShortCode) {
        // The name may not be known yet; the shell shows the code either way.
        self.delegate
            .show_short_code(format!("Device {}", peer.short()), code.to_string());
    }

    fn notice(&self, notice: Notice) {
        let message = match notice {
            Notice::SendFailed { name, .. } => format!("Could not send \"{name}\"."),
            Notice::DuplicateIdentity { .. } => {
                "The same device key is in use on two machines. If one is a cloned virtual \
                 machine, reset its identity in Settings."
                    .to_owned()
            }
        };
        self.delegate.notice(message);
    }
}

struct PasteboardBridge(Arc<dyn ShellDelegate>);

impl Pasteboard for PasteboardBridge {
    fn write_text(&self, text: &str) -> lobbit_core::Result<()> {
        if self.0.write_text(text.to_owned()) {
            Ok(())
        } else {
            Err(lobbit_core::Error::Protocol(
                "pasteboard write failed".into(),
            ))
        }
    }
}

#[derive(uniffi::Object)]
pub struct LobbitApp {
    tokio: tokio::runtime::Runtime,
    runtime: Arc<Runtime>,
    delegate: Arc<dyn ShellDelegate>,
    info: Arc<Info>,
}

fn parse_fp(hex: &str) -> Result<Fingerprint, FfiError> {
    Fingerprint::from_hex(hex).ok_or_else(|| FfiError::from("invalid fingerprint"))
}

/// A new identity (certificate and private key) as PEM, to store in the Keychain.
#[uniffi::export]
pub fn generate_identity_pem() -> Result<String, FfiError> {
    Identity::generate()
        .map(|i| i.to_pem())
        .map_err(FfiError::from)
}

/// A new 32-byte storage key, to store in the Keychain.
#[uniffi::export]
pub fn generate_storage_key() -> Vec<u8> {
    lobbit_store::generate_key().to_vec()
}

#[uniffi::export]
impl LobbitApp {
    #[uniffi::constructor]
    pub fn start(
        config: FfiConfig,
        delegate: Arc<dyn ShellDelegate>,
    ) -> Result<Arc<Self>, FfiError> {
        let identity = Identity::from_pem(&config.identity_pem).map_err(FfiError::from)?;
        let key: lobbit_store::Key = config
            .storage_key
            .as_slice()
            .try_into()
            .map_err(|_| FfiError::from("storage key must be 32 bytes"))?;
        let info = Arc::new(Info {
            alias: config.alias.clone(),
            me: identity.fingerprint(),
            added_only: std::sync::atomic::AtomicBool::new(false),
        });
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(FfiError::from)?;
        let shell = Shell {
            presenter: Box::new(PresenterBridge {
                delegate: delegate.clone(),
                info: info.clone(),
            }),
            pasteboard: Box::new(PasteboardBridge(delegate.clone())),
        };
        let runtime = tokio
            .block_on(Runtime::start(
                Config {
                    alias: config.alias,
                    device_model: config.device_model,
                    identity,
                    storage_key: key,
                    data_dir: PathBuf::from(config.data_dir),
                    inbox_dir: PathBuf::from(config.inbox_dir),
                    pending_dir: PathBuf::from(config.pending_dir),
                    port: config.port,
                    multicast: config.multicast,
                },
                shell,
            ))
            .map_err(FfiError::from)?;
        let app = Arc::new(Self {
            tokio,
            runtime,
            delegate,
            info,
        });
        app.push_state();
        Ok(app)
    }

    pub fn state(&self) -> FfiState {
        convert(&self.runtime.node().state(), &self.info)
    }

    pub fn port(&self) -> u16 {
        self.runtime.port()
    }

    /// For the status line under the island: port, interfaces, who was heard recently.
    pub fn discovery_status(&self) -> FfiDiscovery {
        let s = self.runtime.status();
        FfiDiscovery {
            port: s.port,
            preferred_port: s.preferred_port,
            multicast: s.multicast,
            visible_to_all: s.visible_to_all,
            interfaces: s
                .interfaces
                .iter()
                .map(|(name, ip)| format!("{name} {ip}"))
                .collect(),
            heard: s
                .heard
                .iter()
                .map(|(alias, ip, secs)| format!("{alias} ({ip}) {secs}s ago"))
                .collect(),
        }
    }

    /// Send files or folders. Runs in the background; failures arrive as notices.
    pub fn send_paths(&self, to: String, paths: Vec<String>) {
        let Ok(fp) = parse_fp(&to) else { return };
        let node = self.runtime.node().clone();
        let delegate = self.delegate.clone();
        self.tokio.spawn(async move {
            for path in paths {
                let path = PathBuf::from(path);
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file".into());
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let content = Content::File(FileContent {
                    name: name.clone(),
                    size,
                    path,
                });
                match node.send(&fp, content).await {
                    Ok(SendOutcome::Delivered) => {}
                    Ok(SendOutcome::Queued) => {
                        delegate.notice(format!("\"{name}\" will be sent when the device is back."))
                    }
                    Err(e) => delegate.notice(format!("Could not send \"{name}\": {e}")),
                }
            }
        });
    }

    /// Send text, e.g. the clipboard after hovering a device and pressing ⌘V.
    pub fn send_text(&self, to: String, text: String) {
        let Ok(fp) = parse_fp(&to) else { return };
        let node = self.runtime.node().clone();
        let delegate = self.delegate.clone();
        self.tokio.spawn(async move {
            match node.send(&fp, Content::Text(text)).await {
                Ok(SendOutcome::Delivered) => {}
                Ok(SendOutcome::Queued) => {
                    delegate.notice("The text will be sent when the device is back.".into())
                }
                Err(e) => delegate.notice(format!("Could not send the text: {e}")),
            }
        });
    }

    /// The user copied text locally. Sent to peers with auto-send on.
    pub fn local_copy(&self, text: String) {
        let node = self.runtime.node().clone();
        self.tokio.spawn(async move {
            node.local_copy(&text).await;
        });
    }

    /// Start confirming trust. Returns the short code, or nil for LocalSend peers, which are
    /// confirmed by fingerprint instead.
    pub fn begin_trust(&self, peer: String) -> Result<Option<String>, FfiError> {
        let fp = parse_fp(&peer)?;
        let node = self.runtime.node().clone();
        self.tokio
            .block_on(async move { node.begin_trust(&fp).await })
            .map(|c| c.map(|c| c.to_string()))
            .map_err(FfiError::from)
    }

    pub fn confirm_trust(&self, peer: String) -> Result<(), FfiError> {
        self.runtime
            .node()
            .confirm_trust(&parse_fp(&peer)?)
            .map_err(FfiError::from)
    }

    pub fn untrust(&self, peer: String) -> Result<(), FfiError> {
        self.runtime
            .node()
            .untrust(&parse_fp(&peer)?)
            .map_err(FfiError::from)
    }

    pub fn block(&self, peer: String) -> Result<(), FfiError> {
        self.runtime
            .node()
            .block(&parse_fp(&peer)?)
            .map_err(FfiError::from)
    }

    pub fn unblock(&self, peer: String) -> Result<(), FfiError> {
        self.runtime
            .node()
            .unblock(&parse_fp(&peer)?)
            .map_err(FfiError::from)
    }

    pub fn set_auto_sync(&self, peer: String, send: bool, receive: bool) -> Result<(), FfiError> {
        self.runtime
            .node()
            .set_auto_sync(&parse_fp(&peer)?, send, receive)
            .map_err(FfiError::from)
    }

    pub fn accept(&self, id: u64) -> Result<(), FfiError> {
        self.runtime
            .node()
            .accept(lobbit_core::ItemId(id))
            .map_err(FfiError::from)
    }

    pub fn discard(&self, id: u64) -> Result<(), FfiError> {
        self.runtime
            .node()
            .discard(lobbit_core::ItemId(id))
            .map_err(FfiError::from)
    }

    pub fn clear_clipboard_history(&self) -> Result<(), FfiError> {
        self.runtime
            .node()
            .clear_clipboard_history()
            .map_err(FfiError::from)
    }

    /// Visibility: everyone, or only devices that were added.
    pub fn set_visible_to_all(&self, visible: bool) {
        self.info
            .added_only
            .store(!visible, std::sync::atomic::Ordering::Relaxed);
        self.runtime.set_added_only(!visible);
        self.push_state();
    }

    /// Add a device by host name or IP, e.g. a Mac mini over Tailscale. Port 0 tries 53318,
    /// then 53317.
    pub fn add_address(&self, host: String, port: u16) {
        let rt = self.runtime.clone();
        let delegate = self.delegate.clone();
        self.tokio.spawn(async move {
            if let Err(e) = rt.add_address(&host, port).await {
                delegate.notice(format!("Could not reach {host}: {e}"));
            }
        });
    }

    pub fn stop(&self) {
        self.runtime.stop();
    }
}

impl LobbitApp {
    fn push_state(&self) {
        self.delegate.render(self.state());
    }
}
