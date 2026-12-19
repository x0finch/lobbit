//! LocalSend protocol v2 wire types, plus the optional `lobbit` extension field that native
//! peers add. LocalSend ignores unknown fields.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: &str = "2.1";
/// LocalSend's port: multicast discovery always uses it.
pub const DEFAULT_PORT: u16 = 53317;
/// Lobbit receives on this port, so LocalSend on the same Mac can keep 53317.
pub const LOBBIT_PORT: u16 = 53318;
pub const MULTICAST_ADDR: std::net::Ipv4Addr = std::net::Ipv4Addr::new(224, 0, 0, 167);
/// Texts up to this size travel inline in the `preview` field, as LocalSend does.
pub const MAX_INLINE_TEXT: usize = 16 * 1024;

pub mod path {
    pub const REGISTER: &str = "/api/localsend/v2/register";
    pub const INFO: &str = "/api/localsend/v2/info";
    pub const PREPARE_UPLOAD: &str = "/api/localsend/v2/prepare-upload";
    pub const UPLOAD: &str = "/api/localsend/v2/upload";
    pub const CANCEL: &str = "/api/localsend/v2/cancel";
    /// Native extension: ask the receiver to show the trust short code.
    pub const SHORT_CODE: &str = "/api/lobbit/v1/short-code";
}

/// Present only on native (Lobbit) peers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LobbitInfo {
    /// Extension version.
    pub v: u32,
    /// Random per process. The same fingerprint with two instance ids at once means the key
    /// was copied, e.g. by cloning a virtual machine.
    pub instance: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub alias: String,
    pub version: String,
    #[serde(default)]
    pub device_model: Option<String>,
    #[serde(default)]
    pub device_type: Option<String>,
    pub fingerprint: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub download: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announce: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lobbit: Option<LobbitInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDto {
    pub id: String,
    pub file_name: String,
    pub size: u64,
    pub file_type: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Value>,
}

/// Native extension on prepare-upload.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbitUpload {
    /// `"autoSync"` for clipboard sync; absent or `"manual"` otherwise.
    #[serde(default)]
    pub origin: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrepareUploadRequest {
    pub info: DeviceInfo,
    pub files: HashMap<String, FileDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lobbit: Option<LobbitUpload>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadResponse {
    pub session_id: String,
    pub files: HashMap<String, String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadQuery {
    pub session_id: String,
    pub file_id: String,
    pub token: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelQuery {
    pub session_id: String,
}

/// A best-effort MIME type from a file name.
pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "md" | "log" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "heic" => "image/heic",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_localsend_announcement() {
        let raw = r#"{"alias":"Nice Orange","version":"2.0","deviceModel":"Samsung",
            "deviceType":"mobile","fingerprint":"ABCD","port":53317,"protocol":"https",
            "download":true,"announce":true}"#;
        let info: DeviceInfo = serde_json::from_str(raw).unwrap();
        assert_eq!(info.alias, "Nice Orange");
        assert_eq!(info.announce, Some(true));
        assert!(info.lobbit.is_none());
    }

    #[test]
    fn prepare_upload_round_trip() {
        let raw = r#"{"info":{"alias":"a","version":"2.0","fingerprint":"f","port":1,
            "protocol":"https","download":false},
            "files":{"x":{"id":"x","fileName":"dir/a.png","size":3,"fileType":"image/png",
            "sha256":null,"preview":null}}}"#;
        let req: PrepareUploadRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.files["x"].file_name, "dir/a.png");
        let back = serde_json::to_string(&req).unwrap();
        assert!(back.contains("\"fileName\":\"dir/a.png\""));
    }
}
