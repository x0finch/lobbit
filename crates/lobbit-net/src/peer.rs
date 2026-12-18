//! The sending side: a remote device reached over LocalSend v2.

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use http::{Method, StatusCode};
use lobbit_core::{
    Capabilities, Content, Delivered, Error, Fingerprint, Origin, OutgoingItem, Peer, PeerKind,
    RejectReason, Result, ShortCode,
};

use crate::{
    client::{self, ClientError},
    dto::*,
    identity::Identity,
};

/// How long a receiver may take to answer prepare-upload. LocalSend waits for its user.
const PREPARE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const SHORT_TIMEOUT: Duration = Duration::from_secs(10);
/// Per-file upload limit; generous because files can be large.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);

pub struct NetPeer {
    pub identity: Arc<Identity>,
    pub me: Arc<dyn Fn() -> DeviceInfo + Send + Sync>,
    pub fingerprint: Fingerprint,
    pub kind: PeerKind,
    pub addr: SocketAddr,
}

fn map_client(e: ClientError) -> Error {
    match e {
        ClientError::Unreachable(_) => Error::Offline,
        ClientError::Tls(m) | ClientError::Http(m) => Error::Protocol(m),
    }
}

fn map_status(status: StatusCode) -> Error {
    match status {
        StatusCode::FORBIDDEN => Error::Rejected(RejectReason::Declined),
        StatusCode::TOO_MANY_REQUESTS => Error::Rejected(RejectReason::PendingFull),
        StatusCode::CONFLICT => Error::Rejected(RejectReason::Declined),
        other => Error::Protocol(format!("unexpected status {other}")),
    }
}

/// One file to upload: name relative to what the user picked, and where it is on disk.
struct Part {
    name: String,
    path: PathBuf,
    size: u64,
}

/// Expand a picked file or folder. Folder contents keep their structure in the name
/// (`folder/sub/file.txt`), which LocalSend also understands.
fn expand(root: &Path, display: &str) -> std::io::Result<Vec<Part>> {
    let meta = std::fs::metadata(root)?;
    if meta.is_file() {
        return Ok(vec![Part {
            name: display.to_owned(),
            path: root.to_path_buf(),
            size: meta.len(),
        }]);
    }
    let mut parts = Vec::new();
    let mut stack = vec![(root.to_path_buf(), display.to_owned())];
    while let Some((dir, prefix)) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)?.collect::<std::io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let rel = format!("{prefix}/{name}");
            let ty = entry.file_type()?;
            if ty.is_dir() {
                stack.push((entry.path(), rel));
            } else if ty.is_file() {
                parts.push(Part {
                    name: rel,
                    path: entry.path(),
                    size: entry.metadata()?.len(),
                });
            }
        }
    }
    Ok(parts)
}

impl NetPeer {
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: client::Body,
        timeout: Duration,
    ) -> Result<client::Response> {
        client::request(
            &self.identity,
            self.addr,
            Some(self.fingerprint),
            method,
            path,
            body,
            timeout,
        )
        .await
        .map_err(map_client)
    }

    async fn prepare(
        &self,
        files: HashMap<String, FileDto>,
        origin: Origin,
    ) -> Result<Option<PrepareUploadResponse>> {
        let req = PrepareUploadRequest {
            info: (self.me)(),
            files,
            lobbit: match (self.kind, origin) {
                (PeerKind::Native, Origin::AutoSync) => Some(LobbitUpload {
                    origin: Some("autoSync".into()),
                }),
                _ => None,
            },
        };
        let resp = self
            .call(
                Method::POST,
                path::PREPARE_UPLOAD,
                client::json_body(&req),
                PREPARE_TIMEOUT,
            )
            .await?;
        match resp.status {
            StatusCode::OK => serde_json::from_slice(&resp.body)
                .map(Some)
                .map_err(|e| Error::Protocol(e.to_string())),
            StatusCode::NO_CONTENT => Ok(None),
            other => Err(map_status(other)),
        }
    }

    async fn upload(
        &self,
        session: &str,
        file_id: &str,
        token: &str,
        body: client::Body,
    ) -> Result<()> {
        let path = format!(
            "{}?sessionId={session}&fileId={file_id}&token={token}",
            path::UPLOAD
        );
        let resp = self.call(Method::POST, &path, body, UPLOAD_TIMEOUT).await?;
        if resp.status.is_success() {
            Ok(())
        } else {
            Err(map_status(resp.status))
        }
    }
}

#[async_trait]
impl Peer for NetPeer {
    fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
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
        match item.content {
            Content::Text(text) => {
                let id = "text".to_owned();
                let inline = text.len() <= MAX_INLINE_TEXT;
                let dto = FileDto {
                    id: id.clone(),
                    file_name: "message.txt".into(),
                    size: text.len() as u64,
                    file_type: "text/plain".into(),
                    sha256: None,
                    preview: inline.then(|| text.clone()),
                    metadata: None,
                };
                let resp = self
                    .prepare(HashMap::from([(id.clone(), dto)]), item.origin)
                    .await?;
                if let Some(resp) = resp {
                    // Large text, or an older receiver: upload it as a file.
                    if let Some(token) = resp.files.get(&id) {
                        self.upload(&resp.session_id, &id, token, client::bytes_body(text))
                            .await?;
                    }
                }
                Ok(Delivered)
            }
            Content::File(file) => {
                let parts = expand(&file.path, &file.name)?;
                let files: HashMap<String, FileDto> = parts
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let id = format!("f{i}");
                        let dto = FileDto {
                            id: id.clone(),
                            file_name: p.name.clone(),
                            size: p.size,
                            file_type: mime_for(&p.name).into(),
                            sha256: None,
                            preview: None,
                            metadata: None,
                        };
                        (id, dto)
                    })
                    .collect();
                let Some(resp) = self.prepare(files, item.origin).await? else {
                    return Ok(Delivered);
                };
                for (i, part) in parts.iter().enumerate() {
                    let id = format!("f{i}");
                    // The receiver may accept only some files.
                    let Some(token) = resp.files.get(&id) else {
                        continue;
                    };
                    let body = client::file_body(&part.path).await?;
                    self.upload(&resp.session_id, &id, token, body).await?;
                }
                Ok(Delivered)
            }
        }
    }

    async fn show_short_code(&self, _code: ShortCode) -> Result<()> {
        if self.kind != PeerKind::Native {
            return Err(Error::Unsupported);
        }
        let resp = self
            .call(
                Method::POST,
                path::SHORT_CODE,
                client::bytes_body(Vec::new()),
                SHORT_TIMEOUT,
            )
            .await?;
        match resp.status {
            s if s.is_success() => Ok(()),
            StatusCode::NOT_FOUND => Err(Error::Unsupported),
            other => Err(map_status(other)),
        }
    }
}
