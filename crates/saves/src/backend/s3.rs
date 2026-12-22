//! S3-compatible object storage with SigV4 request signing.

use super::sigv4::{self, Credentials, EMPTY_SHA256};
use super::{CloudStorageProvider, ObjectMeta, check_key, http_err};
use async_trait::async_trait;
use quick_xml::XmlVersion;
use quick_xml::events::Event;
use reqwest::{Method, StatusCode};
use ugl_core::{Error, Result};

pub struct S3 {
    http: reqwest::Client,
    endpoint: url::Url,
    region: String,
    bucket: String,
    prefix: String,
    access_key_id: String,
    secret_access_key: String,
    path_style: bool,
}

struct Response {
    status: StatusCode,
    body: Vec<u8>,
}

impl S3 {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        http: reqwest::Client,
        endpoint: url::Url,
        region: String,
        bucket: String,
        prefix: String,
        access_key_id: String,
        secret_access_key: String,
        path_style: bool,
    ) -> Self {
        let prefix = prefix.trim_matches('/');
        let prefix = if prefix.is_empty() { String::new() } else { format!("{prefix}/") };
        Self { http, endpoint, region, bucket, prefix, access_key_id, secret_access_key, path_style }
    }

    /// (`host[:port]`, encoded path) for an object key (`""` = bucket root).
    fn target(&self, object: &str) -> (String, String) {
        let host = self.endpoint.host_str().unwrap_or_default();
        let port = self.endpoint.port().map(|p| format!(":{p}")).unwrap_or_default();
        let base = self.endpoint.path().trim_end_matches('/');
        let key = sigv4::uri_encode(object, true);
        if self.path_style && key.is_empty() {
            (format!("{host}{port}"), format!("{base}/{}", self.bucket))
        } else if self.path_style {
            (format!("{host}{port}"), format!("{base}/{}/{key}", self.bucket))
        } else {
            (format!("{}.{host}{port}", self.bucket), format!("{base}/{key}"))
        }
    }

    async fn send(&self, method: Method, object: &str, query: &[(&str, &str)], body: Vec<u8>) -> Result<Response> {
        let (host, path) = self.target(object);
        let payload = if body.is_empty() { EMPTY_SHA256.to_string() } else { sigv4::sha256_hex(&body) };
        let amz_date = sigv4::amz_date(time::OffsetDateTime::now_utc());
        let auth = sigv4::authorization(
            &Credentials {
                access_key_id: &self.access_key_id,
                secret_access_key: &self.secret_access_key,
                region: &self.region,
            },
            &sigv4::Request {
                method: method.as_str(),
                host: &host,
                path: &path,
                query,
                headers: &[],
                payload_sha256: &payload,
                amz_date: &amz_date,
            },
        );
        let mut url = format!("{}://{host}{path}", self.endpoint.scheme());
        if !query.is_empty() {
            let q: Vec<String> = query
                .iter()
                .map(|(k, v)| format!("{}={}", sigv4::uri_encode(k, false), sigv4::uri_encode(v, false)))
                .collect();
            url = format!("{url}?{}", q.join("&"));
        }
        let resp = self
            .http
            .request(method, url)
            .header("authorization", auth)
            .header("x-amz-date", amz_date)
            .header("x-amz-content-sha256", payload)
            .body(body)
            .send()
            .await
            .map_err(http_err("S3"))?;
        let status = resp.status();
        let body = resp.bytes().await.map_err(http_err("S3"))?.to_vec();
        Ok(Response { status, body })
    }

    fn fail(resp: &Response) -> Error {
        let code = xml_text(&resp.body, "Code").unwrap_or_default();
        let message = xml_text(&resp.body, "Message").unwrap_or_default();
        let detail = match (code.is_empty(), message.is_empty()) {
            (true, true) => resp.status.to_string(),
            _ => format!("{} {code}: {message}", resp.status.as_u16()),
        };
        Error::Remote { service: "S3", detail }
    }
}

#[async_trait]
impl CloudStorageProvider for S3 {
    fn describe(&self) -> String {
        format!("s3://{}/{}", self.bucket, self.prefix)
    }

    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        check_key(key)?;
        let resp = self.send(Method::PUT, &format!("{}{key}", self.prefix), &[], data).await?;
        if resp.status.is_success() { Ok(()) } else { Err(Self::fail(&resp)) }
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        check_key(key)?;
        let resp = self.send(Method::GET, &format!("{}{key}", self.prefix), &[], Vec::new()).await?;
        match resp.status {
            s if s.is_success() => Ok(Some(resp.body)),
            StatusCode::NOT_FOUND => Ok(None),
            _ => Err(Self::fail(&resp)),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<ObjectMeta>> {
        check_key(prefix.trim_end_matches('/'))?;
        let full = format!("{}{prefix}", self.prefix);
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut query = vec![("list-type", "2"), ("prefix", full.as_str())];
            if let Some(t) = &token {
                query.push(("continuation-token", t.as_str()));
            }
            let resp = self.send(Method::GET, "", &query, Vec::new()).await?;
            if !resp.status.is_success() {
                return Err(Self::fail(&resp));
            }
            let page = parse_list(&resp.body)?;
            out.extend(page.objects.into_iter().filter_map(|o| {
                o.key.strip_prefix(&self.prefix).map(|k| ObjectMeta { key: k.to_string(), size: o.size })
            }));
            match page.next {
                Some(next) if page.truncated => token = Some(next),
                _ => break,
            }
        }
        Ok(out)
    }

    async fn delete(&self, key: &str) -> Result<()> {
        check_key(key)?;
        let resp = self.send(Method::DELETE, &format!("{}{key}", self.prefix), &[], Vec::new()).await?;
        if resp.status.is_success() || resp.status == StatusCode::NOT_FOUND { Ok(()) } else { Err(Self::fail(&resp)) }
    }
}

struct ListPage {
    objects: Vec<ObjectMeta>,
    truncated: bool,
    next: Option<String>,
}

fn parse_list(xml: &[u8]) -> Result<ListPage> {
    let mut reader = quick_xml::Reader::from_reader(xml);
    let mut page = ListPage { objects: Vec::new(), truncated: false, next: None };
    let mut path: Vec<String> = Vec::new();
    let mut key = String::new();
    let mut size = 0u64;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).map_err(|e| Error::parse("S3 listing", e))? {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_string();
                if name == "Contents" {
                    key.clear();
                    size = 0;
                }
                path.push(name);
            }
            Event::End(_) => {
                if path.pop().as_deref() == Some("Contents") && !key.is_empty() {
                    page.objects.push(ObjectMeta { key: std::mem::take(&mut key), size });
                }
            }
            Event::Text(t) => {
                let text = t.xml_content(XmlVersion::Implicit1_0);
                let parent = path.len().checked_sub(2).and_then(|i| path.get(i)).map(String::as_str);
                match (parent, path.last().map(String::as_str)) {
                    (Some("Contents"), Some("Key")) => key.push_str(&text),
                    (Some("Contents"), Some("Size")) => size = text.trim().parse().unwrap_or(0),
                    (_, Some("IsTruncated")) => page.truncated = text.trim() == "true",
                    (_, Some("NextContinuationToken")) => page.next = Some(text.trim().to_string()),
                    _ => {}
                }
            }
            Event::GeneralRef(r) => {
                // An entity inside a key (e.g. `&amp;`).
                if path.last().map(String::as_str) == Some("Key") {
                    let resolved = match r.as_ref() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    };
                    key.push_str(resolved);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(page)
}

/// Text of the first element named `name` (for error bodies).
fn xml_text(xml: &[u8], name: &str) -> Option<String> {
    let mut reader = quick_xml::Reader::from_reader(xml);
    let mut inside = false;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).ok()? {
            Event::Start(e) => inside = e.local_name().as_ref() == name,
            Event::Text(t) if inside => return Some(t.xml_content(XmlVersion::Implicit1_0).trim().to_string()),
            Event::End(_) => inside = false,
            Event::Eof => return None,
            _ => {}
        }
        buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_objects_v2() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>bucket</Name><Prefix>p/</Prefix><KeyCount>2</KeyCount>
  <IsTruncated>true</IsTruncated>
  <NextContinuationToken>1ueGcxLPRx1Tr/XYExHnhbYLgveDs2J/wm36Hy4vbOwM=</NextContinuationToken>
  <Contents><Key>p/ugl-saves/repo.json</Key><Size>120</Size></Contents>
  <Contents><Key>p/ugl-saves/games/a&amp;b/1.meta</Key><Size>7</Size></Contents>
</ListBucketResult>"#;
        let page = parse_list(xml).unwrap();
        assert!(page.truncated);
        assert_eq!(page.next.as_deref(), Some("1ueGcxLPRx1Tr/XYExHnhbYLgveDs2J/wm36Hy4vbOwM="));
        assert_eq!(
            page.objects,
            vec![
                ObjectMeta { key: "p/ugl-saves/repo.json".into(), size: 120 },
                ObjectMeta { key: "p/ugl-saves/games/a&b/1.meta".into(), size: 7 },
            ]
        );
    }

    #[test]
    fn error_body() {
        let xml = b"<Error><Code>AccessDenied</Code><Message>Access Denied</Message></Error>";
        assert_eq!(xml_text(xml, "Code").as_deref(), Some("AccessDenied"));
        assert_eq!(xml_text(xml, "Message").as_deref(), Some("Access Denied"));
    }

    #[test]
    fn addressing_styles() {
        let ep = url::Url::parse("https://s3.eu-central-1.amazonaws.com").unwrap();
        let mk = |path_style| {
            S3::new(
                reqwest::Client::new(),
                ep.clone(),
                "eu-central-1".into(),
                "bkt".into(),
                "/saves/".into(),
                "a".into(),
                "s".into(),
                path_style,
            )
        };
        assert_eq!(
            mk(false).target("saves/x y.meta"),
            ("bkt.s3.eu-central-1.amazonaws.com".into(), "/saves/x%20y.meta".into())
        );
        assert_eq!(mk(true).target("saves/x"), ("s3.eu-central-1.amazonaws.com".into(), "/bkt/saves/x".into()));
        let minio = S3::new(
            reqwest::Client::new(),
            url::Url::parse("http://127.0.0.1:9000").unwrap(),
            "us-east-1".into(),
            "b".into(),
            String::new(),
            "a".into(),
            "s".into(),
            true,
        );
        assert_eq!(minio.target(""), ("127.0.0.1:9000".into(), "/b".into()));
    }
}
