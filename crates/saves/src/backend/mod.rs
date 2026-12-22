//! Storage backends. Every backend stores opaque blobs under `/`-separated
//! keys; the repository layer decides what the keys and blobs are.

mod local;
mod s3;
mod sigv4;
mod webdav;

pub use local::LocalFolder;
pub(crate) use local::write_atomic as local_write_atomic;
pub use s3::S3;
pub use webdav::WebDav;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use ugl_core::{Error, Result};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ObjectMeta {
    /// Full key, relative to the backend root.
    pub key: String,
    pub size: u64,
}

#[async_trait]
pub trait CloudStorageProvider: Send + Sync + 'static {
    /// Human-readable location, for logs and the UI.
    fn describe(&self) -> String;
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()>;
    /// `Ok(None)` when the object does not exist.
    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>>;
    /// Every object whose key starts with `prefix` (a folder path ending in `/`).
    async fn list(&self, prefix: &str) -> Result<Vec<ObjectMeta>>;
    /// Deleting a missing object is not an error.
    async fn delete(&self, key: &str) -> Result<()>;
}

/// Non-secret backend settings, stored in the database. Passwords and secret
/// keys are passed separately and live in the OS keychain.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BackendConfig {
    /// Any folder: a NAS share, a USB drive, or a OneDrive / Google Drive /
    /// Dropbox folder that the provider's own client keeps in sync.
    Local { path: PathBuf },
    #[serde(rename = "webdav")]
    WebDav { url: String, username: String },
    S3 {
        /// e.g. `https://s3.eu-central-1.amazonaws.com`, a MinIO, R2 or B2 endpoint.
        endpoint: String,
        region: String,
        bucket: String,
        #[serde(default)]
        prefix: String,
        access_key_id: String,
        /// `https://endpoint/bucket/key` instead of `https://bucket.endpoint/key`.
        #[serde(default)]
        path_style: bool,
    },
}

impl BackendConfig {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Local { .. } => "local",
            Self::WebDav { .. } => "webdav",
            Self::S3 { .. } => "s3",
        }
    }

    pub fn needs_secret(&self) -> bool {
        !matches!(self, Self::Local { .. })
    }

    /// Short location for the UI (no secrets in here).
    pub fn location(&self) -> String {
        match self {
            Self::Local { path } => path.display().to_string(),
            Self::WebDav { url, username } => format!("{username} @ {url}"),
            Self::S3 { endpoint, bucket, prefix, .. } if prefix.is_empty() => format!("{bucket} @ {endpoint}"),
            Self::S3 { endpoint, bucket, prefix, .. } => format!("{bucket}/{prefix} @ {endpoint}"),
        }
    }

    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Local { path } => {
                if !path.is_absolute() {
                    return Err(Error::parse("backup folder", "must be an absolute path"));
                }
            }
            Self::WebDav { url, username } => {
                check_url(url, "WebDAV URL")?;
                if username.trim().is_empty() {
                    return Err(Error::parse("WebDAV user name", "required"));
                }
            }
            Self::S3 { endpoint, region, bucket, access_key_id, prefix, .. } => {
                check_url(endpoint, "S3 endpoint")?;
                if region.trim().is_empty() || !region.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                    return Err(Error::parse("S3 region", "e.g. us-east-1 (use auto for R2)"));
                }
                let bucket_ok = (3..=63).contains(&bucket.len())
                    && bucket.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.');
                if !bucket_ok {
                    return Err(Error::parse("S3 bucket", "3–63 lowercase letters, digits, '-' or '.'"));
                }
                if access_key_id.trim().is_empty() {
                    return Err(Error::parse("S3 access key ID", "required"));
                }
                if prefix.contains("..") || prefix.starts_with('/') {
                    return Err(Error::parse("S3 prefix", "must be a relative path"));
                }
            }
        }
        Ok(())
    }
}

/// Credentials must not travel in plaintext over the internet. Plain http is
/// accepted only for loopback and private-network hosts (a NAS at home).
fn check_url(raw: &str, what: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw.trim()).map_err(|e| Error::parse(what, e))?;
    match url.scheme() {
        "https" => {}
        "http" if is_local_host(&url) => {}
        "http" => return Err(Error::parse(what, "use https (plain http is only allowed on your local network)")),
        other => return Err(Error::parse(what, format!("unsupported scheme {other}"))),
    }
    if url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err(Error::parse(what, "expected https://host/path without credentials in it"));
    }
    Ok(url)
}

fn is_local_host(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00,
        Some(url::Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            d == "localhost" || d.ends_with(".local") || d.ends_with(".lan") || d.ends_with(".home.arpa")
        }
        None => false,
    }
}

/// Build a backend from its settings and keychain secret.
pub fn connect(
    config: &BackendConfig,
    secret: Option<String>,
    http: reqwest::Client,
) -> Result<Arc<dyn CloudStorageProvider>> {
    config.validate()?;
    let need = || Error::Secret("the password for this backup location is missing from the keychain".into());
    Ok(match config {
        BackendConfig::Local { path } => Arc::new(LocalFolder::new(path.clone())),
        BackendConfig::WebDav { url, username } => {
            Arc::new(WebDav::new(http, check_url(url, "WebDAV URL")?, username.clone(), secret.ok_or_else(need)?))
        }
        BackendConfig::S3 { endpoint, region, bucket, prefix, access_key_id, path_style } => Arc::new(S3::new(
            http,
            check_url(endpoint, "S3 endpoint")?,
            region.clone(),
            bucket.clone(),
            prefix.clone(),
            access_key_id.clone(),
            secret.ok_or_else(need)?,
            *path_style,
        )),
    })
}

/// Keys are produced by the repository layer; reject anything that could
/// escape the backend root.
pub(crate) fn check_key(key: &str) -> Result<()> {
    let ok = !key.is_empty()
        && !key.starts_with('/')
        && key.split('/').all(|seg| seg != ".." && seg != ".")
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b));
    if ok { Ok(()) } else { Err(Error::parse("storage key", key)) }
}

pub(crate) fn http_err(service: &'static str) -> impl Fn(reqwest::Error) -> Error {
    move |e| Error::Http(format!("{service}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_rules() {
        assert!(check_url("https://dav.example.com/remote.php/dav/files/me/", "x").is_ok());
        assert!(check_url("http://192.168.1.10:5005/saves", "x").is_ok());
        assert!(check_url("http://nas.local/saves", "x").is_ok());
        assert!(check_url("http://127.0.0.1:8080/", "x").is_ok());
        assert!(check_url("http://dav.example.com/", "x").is_err());
        assert!(check_url("https://user:pw@dav.example.com/", "x").is_err());
        assert!(check_url("ftp://dav.example.com/", "x").is_err());
    }

    #[test]
    fn keys_cannot_escape() {
        assert!(check_key("ugl-saves/games/celeste/1.meta").is_ok());
        assert!(check_key("../x").is_err());
        assert!(check_key("/abs").is_err());
        assert!(check_key("a/./b").is_err());
        assert!(check_key("a\\b").is_err());
        assert!(check_key("").is_err());
    }

    #[test]
    fn config_serializes_with_kind_tag() {
        let c = BackendConfig::WebDav { url: "https://x/".into(), username: "me".into() };
        let json = serde_json::to_value(&c).unwrap();
        assert_eq!(json["kind"], "webdav");
        assert_eq!(serde_json::from_value::<BackendConfig>(json).unwrap(), c);
    }
}
