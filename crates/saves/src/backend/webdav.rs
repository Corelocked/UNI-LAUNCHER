//! WebDAV (Nextcloud, ownCloud, Synology/QNAP NAS, Box, Koofr, ...).

use super::{CloudStorageProvider, ObjectMeta, check_key, http_err};
use async_trait::async_trait;
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use quick_xml::XmlVersion;
use quick_xml::events::Event;
use reqwest::{Method, StatusCode};
use std::collections::HashSet;
use std::sync::Mutex;
use ugl_core::{Error, Result};

/// Characters escaped in a path segment.
const SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}')
    .add(b'/');

const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/></d:prop></d:propfind>"#;

pub struct WebDav {
    http: reqwest::Client,
    /// Always ends with `/`.
    base: url::Url,
    username: String,
    password: String,
    /// Collections known to exist, so MKCOL runs once per folder.
    made: Mutex<HashSet<String>>,
}

impl WebDav {
    pub fn new(http: reqwest::Client, mut base: url::Url, username: String, password: String) -> Self {
        if !base.path().ends_with('/') {
            let p = format!("{}/", base.path());
            base.set_path(&p);
        }
        Self { http, base, username, password, made: Mutex::new(HashSet::new()) }
    }

    fn url(&self, key: &str) -> url::Url {
        let encoded: Vec<String> = key.split('/').map(|s| utf8_percent_encode(s, SEGMENT).to_string()).collect();
        self.base.join(&encoded.join("/")).expect("relative path joins onto a valid base URL")
    }

    fn request(&self, method: Method, key: &str) -> reqwest::RequestBuilder {
        self.http.request(method, self.url(key)).basic_auth(&self.username, Some(&self.password))
    }

    fn fail(status: StatusCode, what: &str) -> Error {
        let hint = match status {
            StatusCode::UNAUTHORIZED => " (check the user name and password; Nextcloud needs an app password)",
            StatusCode::FORBIDDEN => " (no permission for this folder)",
            StatusCode::INSUFFICIENT_STORAGE => " (the server is out of space)",
            _ => "",
        };
        Error::Remote { service: "WebDAV", detail: format!("{what}: {status}{hint}") }
    }

    /// Create every missing parent collection of `key`.
    async fn ensure_parents(&self, key: &str) -> Result<()> {
        let Some((dir, _)) = key.rsplit_once('/') else { return Ok(()) };
        // The folder in the configured URL itself may not exist yet.
        if !self.made.lock().expect("made lock").contains("") {
            let resp = self
                .http
                .request(Method::from_bytes(b"MKCOL").expect("valid method"), self.base.clone())
                .basic_auth(&self.username, Some(&self.password))
                .send()
                .await
                .map_err(http_err("WebDAV"))?;
            if resp.status() == StatusCode::CONFLICT {
                return Err(Error::Remote {
                    service: "WebDAV",
                    detail: "the folder in the URL does not exist and neither does its parent".into(),
                });
            }
            // 201 created, 405 exists; anything else surfaces on the next request.
            self.made.lock().expect("made lock").insert(String::new());
        }
        let mut path = String::new();
        for seg in dir.split('/') {
            path.push_str(seg);
            path.push('/');
            if self.made.lock().expect("made lock").contains(&path) {
                continue;
            }
            let resp = self
                .request(Method::from_bytes(b"MKCOL").expect("valid method"), &path)
                .send()
                .await
                .map_err(http_err("WebDAV"))?;
            match resp.status() {
                // 405: already exists
                s if s.is_success() || s == StatusCode::METHOD_NOT_ALLOWED => {
                    self.made.lock().expect("made lock").insert(path.clone());
                }
                s => return Err(Self::fail(s, "create folder")),
            }
        }
        Ok(())
    }

    async fn propfind(&self, key: &str) -> Result<Option<Vec<DavEntry>>> {
        let resp = self
            .request(Method::from_bytes(b"PROPFIND").expect("valid method"), key)
            .header("Depth", "1")
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(PROPFIND_BODY)
            .send()
            .await
            .map_err(http_err("WebDAV"))?;
        match resp.status() {
            StatusCode::MULTI_STATUS | StatusCode::OK => {}
            StatusCode::NOT_FOUND => return Ok(None),
            s => return Err(Self::fail(s, "list folder")),
        }
        let body = resp.bytes().await.map_err(http_err("WebDAV"))?;
        parse_multistatus(&body).map(Some)
    }

    /// Key (relative to the base) of an href from a multistatus response.
    fn key_of(&self, href: &str) -> Option<String> {
        let path = match url::Url::parse(href) {
            Ok(abs) => abs.path().to_string(),
            Err(_) => href.to_string(),
        };
        let decoded = percent_decode_str(&path).decode_utf8_lossy().into_owned();
        let base = percent_decode_str(self.base.path()).decode_utf8_lossy().into_owned();
        decoded.strip_prefix(&base).map(|k| k.trim_end_matches('/').to_string())
    }
}

#[async_trait]
impl CloudStorageProvider for WebDav {
    fn describe(&self) -> String {
        self.base.to_string()
    }

    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        check_key(key)?;
        self.ensure_parents(key).await?;
        let resp = self.request(Method::PUT, key).body(data).send().await.map_err(http_err("WebDAV"))?;
        if resp.status().is_success() { Ok(()) } else { Err(Self::fail(resp.status(), "upload")) }
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        check_key(key)?;
        let resp = self.request(Method::GET, key).send().await.map_err(http_err("WebDAV"))?;
        match resp.status() {
            s if s.is_success() => Ok(Some(resp.bytes().await.map_err(http_err("WebDAV"))?.to_vec())),
            StatusCode::NOT_FOUND => Ok(None),
            s => Err(Self::fail(s, "download")),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<ObjectMeta>> {
        let root = prefix.trim_end_matches('/');
        check_key(root)?;
        let mut out = Vec::new();
        // Depth: infinity is disabled on most servers; walk one level at a time.
        let mut pending = vec![format!("{root}/")];
        let mut visited = HashSet::new();
        while let Some(dir) = pending.pop() {
            if !visited.insert(dir.clone()) || visited.len() > 10_000 {
                continue;
            }
            let Some(entries) = self.propfind(&dir).await? else { continue };
            for e in entries {
                let Some(key) = self.key_of(&e.href) else { continue };
                if key.is_empty() || format!("{key}/") == dir || !key.starts_with(root) {
                    continue;
                }
                if e.collection {
                    pending.push(format!("{key}/"));
                } else {
                    out.push(ObjectMeta { key, size: e.size });
                }
            }
        }
        Ok(out)
    }

    async fn delete(&self, key: &str) -> Result<()> {
        check_key(key)?;
        let resp = self.request(Method::DELETE, key).send().await.map_err(http_err("WebDAV"))?;
        match resp.status() {
            s if s.is_success() || s == StatusCode::NOT_FOUND => Ok(()),
            s => Err(Self::fail(s, "delete")),
        }
    }
}

#[derive(Debug, Default, PartialEq)]
struct DavEntry {
    href: String,
    collection: bool,
    size: u64,
}

fn parse_multistatus(xml: &[u8]) -> Result<Vec<DavEntry>> {
    let mut reader = quick_xml::Reader::from_reader(xml);
    let mut out = Vec::new();
    let mut current: Option<DavEntry> = None;
    let mut element = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).map_err(|e| Error::parse("WebDAV listing", e))? {
            Event::Start(e) => {
                element = e.local_name().as_ref().to_string();
                match element.as_str() {
                    "response" => current = Some(DavEntry::default()),
                    "collection" => current.iter_mut().for_each(|c| c.collection = true),
                    _ => {}
                }
            }
            Event::Empty(e) => {
                if e.local_name().as_ref() == "collection"
                    && let Some(c) = current.as_mut()
                {
                    c.collection = true;
                }
            }
            Event::Text(t) => {
                let text = t.xml_content(XmlVersion::Implicit1_0);
                if let Some(c) = current.as_mut() {
                    match element.as_str() {
                        "href" => c.href.push_str(text.trim()),
                        "getcontentlength" => c.size = text.trim().parse().unwrap_or(0),
                        _ => {}
                    }
                }
            }
            Event::GeneralRef(r) => {
                if element == "href"
                    && let Some(c) = current.as_mut()
                {
                    c.href.push_str(match r.as_ref() {
                        "amp" => "&",
                        "apos" => "'",
                        "quot" => "\"",
                        "lt" => "<",
                        "gt" => ">",
                        _ => "",
                    });
                }
            }
            Event::End(e) => {
                if e.local_name().as_ref() == "response"
                    && let Some(c) = current.take()
                {
                    out.push(c);
                }
                element.clear();
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nextcloud_style_multistatus() {
        let xml = br#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">
 <d:response><d:href>/remote.php/dav/files/me/Saves/ugl-saves/games/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
 <d:response><d:href>/remote.php/dav/files/me/Saves/ugl-saves/games/My%20Game/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection></d:collection></d:resourcetype></d:prop></d:propstat></d:response>
 <d:response><d:href>https://cloud.example.com/remote.php/dav/files/me/Saves/ugl-saves/repo.json</d:href>
  <d:propstat><d:prop><d:resourcetype/><d:getcontentlength>321</d:getcontentlength></d:prop></d:propstat></d:response>
</d:multistatus>"#;
        let entries = parse_multistatus(xml).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].collection && entries[1].collection && !entries[2].collection);
        assert_eq!(entries[2].size, 321);

        let dav = WebDav::new(
            reqwest::Client::new(),
            url::Url::parse("https://cloud.example.com/remote.php/dav/files/me/Saves").unwrap(),
            "me".into(),
            "pw".into(),
        );
        assert_eq!(dav.key_of(&entries[1].href).as_deref(), Some("ugl-saves/games/My Game"));
        assert_eq!(dav.key_of(&entries[2].href).as_deref(), Some("ugl-saves/repo.json"));
        assert_eq!(
            dav.url("ugl-saves/a b/c").as_str(),
            "https://cloud.example.com/remote.php/dav/files/me/Saves/ugl-saves/a%20b/c"
        );
    }
}
