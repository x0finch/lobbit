//! HTTPS server for the LocalSend v2 receive side, plus the native short-code endpoint.
//!
//! The sender's identity is the fingerprint of the client certificate it presented (mutual
//! TLS), never the fingerprint it claims in the JSON body. A sender without a certificate is
//! anonymous: it can only ever reach Pending.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    body::Body,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use futures::StreamExt;
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use lobbit_core::{
    Content, Error, FileContent, Fingerprint, IncomingItem, Node, Origin, RejectReason,
};
use rand::{distributions::Alphanumeric, Rng};
use rustls::ServerConfig;
use tokio::{io::AsyncWriteExt, net::TcpListener, sync::mpsc};
use tokio_rustls::TlsAcceptor;

use crate::dto::*;

/// Something learned about a device from an incoming request.
#[derive(Clone, Debug)]
pub struct Hint {
    pub info: DeviceInfo,
    pub ip: IpAddr,
    /// Fingerprint proven by the client certificate, if one was presented.
    pub proven: Option<Fingerprint>,
}

#[derive(Clone, Copy, Debug)]
pub struct Conn {
    pub ip: IpAddr,
    pub client: Option<Fingerprint>,
}

impl Conn {
    /// Who sent this request. Anonymous senders get a per-address placeholder that is never in
    /// the registry, so the policy treats them as untrusted.
    pub fn sender(&self) -> Fingerprint {
        self.client.unwrap_or_else(|| {
            Fingerprint::of_certificate(format!("anonymous:{}", self.ip).as_bytes())
        })
    }
}

struct Session {
    sender: Fingerprint,
    ip: IpAddr,
    origin: Origin,
    dir: PathBuf,
    files: HashMap<String, (String, FileDto)>,
}

pub struct ServerState {
    pub node: Arc<Node>,
    pub me: Arc<dyn Fn() -> DeviceInfo + Send + Sync>,
    pub staging: PathBuf,
    pub hints: mpsc::UnboundedSender<Hint>,
    sessions: Mutex<HashMap<String, Session>>,
}

impl ServerState {
    pub fn new(
        node: Arc<Node>,
        me: Arc<dyn Fn() -> DeviceInfo + Send + Sync>,
        staging: PathBuf,
        hints: mpsc::UnboundedSender<Hint>,
    ) -> Arc<Self> {
        Arc::new(Self {
            node,
            me,
            staging,
            hints,
            sessions: Mutex::new(HashMap::new()),
        })
    }
}

fn random_id() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(24)
        .map(char::from)
        .collect()
}

fn status_for(err: &Error) -> StatusCode {
    match err {
        Error::Rejected(RejectReason::PendingFull) => StatusCode::TOO_MANY_REQUESTS,
        Error::Rejected(_) => StatusCode::FORBIDDEN,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub fn router(state: Arc<ServerState>) -> Router {
    Router::new()
        .route(path::REGISTER, post(register))
        .route(path::INFO, get(info))
        .route(path::PREPARE_UPLOAD, post(prepare_upload))
        .route(path::UPLOAD, post(upload))
        .route(path::CANCEL, post(cancel))
        .route(path::SHORT_CODE, post(short_code))
        .with_state(state)
}

async fn register(
    State(s): State<Arc<ServerState>>,
    Extension(conn): Extension<Conn>,
    Json(info): Json<DeviceInfo>,
) -> Json<DeviceInfo> {
    let _ = s.hints.send(Hint {
        info,
        ip: conn.ip,
        proven: conn.client,
    });
    Json((s.me)())
}

async fn info(State(s): State<Arc<ServerState>>) -> Json<DeviceInfo> {
    Json((s.me)())
}

async fn prepare_upload(
    State(s): State<Arc<ServerState>>,
    Extension(conn): Extension<Conn>,
    Json(req): Json<PrepareUploadRequest>,
) -> Response {
    let _ = s.hints.send(Hint {
        info: req.info.clone(),
        ip: conn.ip,
        proven: conn.client,
    });
    let sender = conn.sender();
    let origin = match req.lobbit.as_ref().and_then(|l| l.origin.as_deref()) {
        Some("autoSync") => Origin::AutoSync,
        _ => Origin::Manual,
    };

    // A single text file with its preview is a message: no upload follows.
    if req.files.len() == 1 {
        let file = req.files.values().next().expect("one file");
        if file.file_type.starts_with("text/") {
            if let Some(text) = &file.preview {
                let item = IncomingItem {
                    sender,
                    content: Content::Text(text.clone()),
                    origin,
                };
                return match s.node.receive(item) {
                    Ok(_) => StatusCode::NO_CONTENT.into_response(),
                    Err(e) => status_for(&e).into_response(),
                };
            }
        }
    }
    if req.files.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }

    for file in req.files.values() {
        let probe = Content::File(FileContent {
            name: file.file_name.clone(),
            size: file.size,
            path: PathBuf::new(),
        });
        if let Err(e) = s.node.precheck(&sender, &probe, origin) {
            return status_for(&e).into_response();
        }
    }

    let session_id = random_id();
    let files: HashMap<_, _> = req
        .files
        .into_iter()
        .map(|(id, dto)| (id, (random_id(), dto)))
        .collect();
    let tokens = files
        .iter()
        .map(|(id, (token, _))| (id.clone(), token.clone()))
        .collect();
    s.sessions.lock().unwrap().insert(
        session_id.clone(),
        Session {
            sender,
            ip: conn.ip,
            origin,
            dir: s.staging.join(&session_id),
            files,
        },
    );
    Json(PrepareUploadResponse {
        session_id,
        files: tokens,
    })
    .into_response()
}

async fn upload(
    State(s): State<Arc<ServerState>>,
    Extension(conn): Extension<Conn>,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> Response {
    let (sender, origin, dto, dir) = {
        let mut sessions = s.sessions.lock().unwrap();
        let Some(session) = sessions.get_mut(&q.session_id) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        if session.ip != conn.ip {
            return StatusCode::FORBIDDEN.into_response();
        }
        match session.files.get(&q.file_id) {
            Some((token, _)) if *token == q.token => {}
            _ => return StatusCode::FORBIDDEN.into_response(),
        }
        let (_, dto) = session.files.remove(&q.file_id).expect("checked");
        let out = (session.sender, session.origin, dto, session.dir.clone());
        if session.files.is_empty() {
            sessions.remove(&q.session_id);
        }
        out
    };

    if tokio::fs::create_dir_all(&dir).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    // Stored under a random name; the peer-supplied name is only used when landing.
    let staged = dir.join(random_id());
    let written = async {
        let mut file = tokio::fs::File::create(&staged).await?;
        let mut stream = body.into_data_stream();
        let mut total: u64 = 0;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(std::io::Error::other)?;
            total += chunk.len() as u64;
            if total > dto.size {
                return Err(std::io::Error::other("more bytes than announced"));
            }
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok::<_, std::io::Error>(total)
    }
    .await;
    let size = match written {
        Ok(n) => n,
        Err(_) => {
            let _ = tokio::fs::remove_file(&staged).await;
            return StatusCode::BAD_REQUEST.into_response();
        }
    };

    let item = IncomingItem {
        sender,
        content: Content::File(FileContent {
            name: dto.file_name,
            size,
            path: staged.clone(),
        }),
        origin,
    };
    let node = s.node.clone();
    let result = tokio::task::spawn_blocking(move || node.receive(item))
        .await
        .unwrap_or_else(|e| Err(Error::Protocol(e.to_string())));
    match result {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => {
            let _ = tokio::fs::remove_file(&staged).await;
            status_for(&e).into_response()
        }
    }
}

async fn cancel(
    State(s): State<Arc<ServerState>>,
    Extension(conn): Extension<Conn>,
    Query(q): Query<CancelQuery>,
) -> StatusCode {
    let removed = {
        let mut sessions = s.sessions.lock().unwrap();
        match sessions.get(&q.session_id) {
            Some(session) if session.ip == conn.ip => sessions.remove(&q.session_id),
            _ => None,
        }
    };
    if let Some(session) = removed {
        let _ = tokio::fs::remove_dir_all(session.dir).await;
    }
    StatusCode::OK
}

async fn short_code(
    State(s): State<Arc<ServerState>>,
    Extension(conn): Extension<Conn>,
) -> StatusCode {
    match conn.client {
        Some(fp) => {
            s.node.short_code_requested(&fp);
            StatusCode::NO_CONTENT
        }
        None => StatusCode::UNAUTHORIZED,
    }
}

/// Accept connections until the listener fails.
pub async fn serve(listener: TcpListener, tls: Arc<ServerConfig>, router: Router) {
    let acceptor = TlsAcceptor::from(tls);
    loop {
        let Ok((tcp, peer)) = listener.accept().await else {
            continue;
        };
        let acceptor = acceptor.clone();
        let router = router.clone();
        tokio::spawn(async move {
            let _ = handle(acceptor, tcp, peer, router).await;
        });
    }
}

async fn handle(
    acceptor: TlsAcceptor,
    tcp: tokio::net::TcpStream,
    peer: SocketAddr,
    router: Router,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let tls = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(tcp)).await??;
    let client = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|certs| certs.first())
        .map(|c| Fingerprint::of_certificate(c));
    let conn = Conn {
        ip: peer.ip().to_canonical(),
        client,
    };
    let service = TowerToHyperService::new(router.layer(Extension(conn)));
    hyper::server::conn::http1::Builder::new()
        .serve_connection(TokioIo::new(tls), service)
        .await?;
    Ok(())
}
