//! A minimal HTTPS client: one request per connection, mutual TLS, pinned server certificate.

use std::{net::SocketAddr, path::Path, time::Duration};

use bytes::Bytes;
use futures::TryStreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{combinators::BoxBody, BodyExt, Full, StreamBody};
use hyper::body::Frame;
use hyper_util::rt::TokioIo;
use lobbit_core::Fingerprint;
use rustls_pki_types::ServerName;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_util::io::ReaderStream;

use crate::{identity::Identity, tls};

pub type Body = BoxBody<Bytes, std::io::Error>;

#[derive(Debug)]
pub enum ClientError {
    /// Could not connect or the connection broke: treat the peer as offline.
    Unreachable(String),
    /// TLS failed, including a fingerprint mismatch.
    Tls(String),
    Http(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Unreachable(e) => write!(f, "unreachable: {e}"),
            ClientError::Tls(e) => write!(f, "tls: {e}"),
            ClientError::Http(e) => write!(f, "http: {e}"),
        }
    }
}

#[derive(Debug)]
pub struct Response {
    pub status: StatusCode,
    pub body: Bytes,
    /// Fingerprint of the server certificate actually presented.
    pub server: Fingerprint,
}

pub fn json_body(value: &impl serde::Serialize) -> Body {
    let bytes = serde_json::to_vec(value).expect("serializable");
    Full::new(Bytes::from(bytes))
        .map_err(|never| match never {})
        .boxed()
}

pub fn bytes_body(bytes: impl Into<Bytes>) -> Body {
    Full::new(bytes.into())
        .map_err(|never| match never {})
        .boxed()
}

pub async fn file_body(path: &Path) -> std::io::Result<Body> {
    let file = tokio::fs::File::open(path).await?;
    let stream = ReaderStream::new(file).map_ok(Frame::data);
    Ok(BodyExt::boxed(StreamBody::new(stream)))
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

pub async fn request(
    identity: &Identity,
    addr: SocketAddr,
    expected: Option<Fingerprint>,
    method: Method,
    path_and_query: &str,
    body: Body,
    timeout: Duration,
) -> Result<Response, ClientError> {
    let (config, seen) =
        tls::client_config(identity, expected).map_err(|e| ClientError::Tls(e.to_string()))?;
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| ClientError::Unreachable("connect timeout".into()))?
        .map_err(|e| ClientError::Unreachable(e.to_string()))?;
    let name = ServerName::IpAddress(addr.ip().into());
    let tls = tokio::time::timeout(
        CONNECT_TIMEOUT,
        TlsConnector::from(config).connect(name, tcp),
    )
    .await
    .map_err(|_| ClientError::Unreachable("tls timeout".into()))?
    .map_err(|e| ClientError::Tls(e.to_string()))?;
    let server = seen
        .lock()
        .unwrap()
        .ok_or_else(|| ClientError::Tls("no server certificate".into()))?;

    let (mut sender, conn) = hyper::client::conn::http1::handshake::<_, Body>(TokioIo::new(tls))
        .await
        .map_err(|e| ClientError::Unreachable(e.to_string()))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(method)
        .uri(path_and_query)
        .header(http::header::HOST, addr.to_string())
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(body)
        .map_err(|e| ClientError::Http(e.to_string()))?;
    let exchange = async {
        let resp = sender
            .send_request(req)
            .await
            .map_err(|e| ClientError::Unreachable(e.to_string()))?;
        let status = resp.status();
        let body = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| ClientError::Unreachable(e.to_string()))?
            .to_bytes();
        Ok::<_, ClientError>((status, body))
    };
    let (status, body) = tokio::time::timeout(timeout, exchange)
        .await
        .map_err(|_| ClientError::Unreachable("request timeout".into()))??;
    Ok(Response {
        status,
        body,
        server,
    })
}
