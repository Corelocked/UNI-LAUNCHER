//! Epic Games account linking — **Tier 2 (unofficial)**, off unless the user opts in.
//!
//! Epic offers no public API for listing a user's library. This uses the same
//! endpoints and public launcher client credentials as the open-source
//! Legendary / Heroic launchers, which have used them for years:
//!
//! 1. The user signs in on epicgames.com in their own browser and copies the
//!    one-time `authorizationCode` Epic shows. We never see their password.
//! 2. The code is exchanged for a refresh token, stored only in the OS keychain.
//!    Epic rotates it on every use; the new one replaces the old.
//! 3. Library items + catalog metadata (titles, artwork) are read-only.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use ugl_core::account::{AccountConnector, LinkRequest, LinkedAccount, OwnedSync, Tier};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, Error, LaunchSpec, PlatformId, Result};

const OAUTH: &str = "https://account-public-service-prod03.ol.epicgames.com/account/api/oauth/token";
const LIBRARY: &str = "https://library-service.live.use1a.on.epicgames.com/library/api/public/items";
const CATALOG: &str = "https://catalog-public-service-prod06.ol.epicgames.com/catalog/api/shared/namespace";
// Public launcher client credentials (published in Legendary/Heroic). Not a user secret.
const CLIENT_ID: &str = "34a02cf8f4414e29b15921876da36f9a";
const CLIENT_SECRET: &str = "daafbccc737745039dffe53d94fc76cf";
const CATALOG_CONCURRENCY: usize = 8;

/// The page the user opens to sign in and obtain an authorization code.
pub fn login_url() -> String {
    let redirect = format!("https://www.epicgames.com/id/api/redirect?clientId={CLIENT_ID}&responseType=code");
    let encoded: String = url::form_urlencoded::byte_serialize(redirect.as_bytes()).collect();
    format!("https://www.epicgames.com/id/login?redirectUrl={encoded}")
}

pub struct EpicAccount {
    http: reqwest::Client,
}

impl EpicAccount {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    async fn token(&self, form: &[(&str, &str)]) -> Result<TokenResponse> {
        let resp = self
            .http
            .post(OAUTH)
            .basic_auth(CLIENT_ID, Some(CLIENT_SECRET))
            .form(form)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        let body: serde_json::Value = resp.json().await.map_err(|e| Error::Http(e.to_string()))?;
        if let Some(code) = body.get("errorCode").and_then(|c| c.as_str()) {
            let detail = match code {
                "errors.com.epicgames.account.oauth.authorization_code_not_found" => {
                    "the authorization code is invalid or already used; sign in again for a new one".to_string()
                }
                "errors.com.epicgames.account.auth_token.invalid_refresh_token" => {
                    "the saved session expired; link the account again".to_string()
                }
                other => body.get("errorMessage").and_then(|m| m.as_str()).unwrap_or(other).to_string(),
            };
            return Err(Error::Remote { service: "Epic Games", detail });
        }
        if !status.is_success() {
            return Err(Error::Remote { service: "Epic Games", detail: format!("HTTP {status}") });
        }
        serde_json::from_value(body).map_err(|e| Error::Remote { service: "Epic Games", detail: e.to_string() })
    }

    async fn library(&self, access: &str) -> Result<Vec<LibraryRecord>> {
        let mut records = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut req = self.http.get(LIBRARY).bearer_auth(access).query(&[("includeMetadata", "true")]);
            if let Some(c) = &cursor {
                req = req.query(&[("cursor", c.as_str())]);
            }
            let resp = req.send().await.map_err(|e| Error::Http(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(Error::Remote { service: "Epic Games", detail: format!("library HTTP {}", resp.status()) });
            }
            let page: LibraryPage = resp.json().await.map_err(|e| Error::Http(e.to_string()))?;
            records.extend(page.records);
            cursor = page.response_metadata.and_then(|m| m.next_cursor).filter(|c| !c.is_empty());
            if cursor.is_none() {
                return Ok(records);
            }
        }
    }

    /// Catalog details for all records, one bulk request per namespace, a few at a time.
    async fn catalog(&self, access: &str, records: &[LibraryRecord]) -> BTreeMap<String, CatalogItem> {
        let mut by_ns: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for r in records {
            by_ns.entry(r.namespace.as_str()).or_default().push(r.catalog_item_id.as_str());
        }
        let limit = Arc::new(tokio::sync::Semaphore::new(CATALOG_CONCURRENCY));
        let mut set = tokio::task::JoinSet::new();
        for (ns, ids) in by_ns {
            let (http, access, limit) = (self.http.clone(), access.to_string(), Arc::clone(&limit));
            let url = format!("{CATALOG}/{ns}/bulk/items");
            let mut query: Vec<(String, String)> = ids.iter().map(|id| ("id".to_string(), id.to_string())).collect();
            query.extend([
                ("includeDLCDetails".into(), "true".into()),
                ("includeMainGameDetails".into(), "true".into()),
                ("country".into(), "US".into()),
                ("locale".into(), "en".into()),
            ]);
            set.spawn(async move {
                let _permit = limit.acquire_owned().await;
                let resp = http.get(url).bearer_auth(access).query(&query).send().await.ok()?;
                resp.json::<BTreeMap<String, CatalogItem>>().await.ok()
            });
        }
        let mut out = BTreeMap::new();
        while let Some(res) = set.join_next().await {
            if let Ok(Some(items)) = res {
                out.extend(items);
            }
        }
        out
    }
}

/// Accept the bare code or the whole JSON blob Epic's redirect page shows.
fn extract_code(input: &str) -> Option<String> {
    let input = input.trim();
    let code = match serde_json::from_str::<serde_json::Value>(input) {
        Ok(v) => v.get("authorizationCode")?.as_str()?.to_string(),
        Err(_) => input.trim_matches('"').to_string(),
    };
    (code.len() == 32 && code.bytes().all(|b| b.is_ascii_hexdigit())).then_some(code)
}

#[async_trait::async_trait]
impl AccountConnector for EpicAccount {
    fn platform(&self) -> PlatformId {
        PlatformId::Epic
    }

    fn tier(&self) -> Tier {
        Tier::Unofficial
    }

    async fn link(&self, request: LinkRequest) -> Result<LinkedAccount> {
        let LinkRequest::EpicAuthCode { code } = request else {
            return Err(Error::Unsupported("Epic links with an authorization code".into()));
        };
        let code = extract_code(&code).ok_or_else(|| {
            Error::parse("authorization code", "paste the 32-character authorizationCode Epic showed after sign-in")
        })?;
        let token =
            self.token(&[("grant_type", "authorization_code"), ("code", code.as_str()), ("token_type", "eg1")]).await?;
        Ok(LinkedAccount {
            account_id: token.account_id,
            display_name: token.display_name,
            secret: token.refresh_token,
        })
    }

    async fn fetch_owned(&self, _account_id: &str, secret: &str) -> Result<OwnedSync> {
        let token =
            self.token(&[("grant_type", "refresh_token"), ("refresh_token", secret), ("token_type", "eg1")]).await?;
        let records: Vec<LibraryRecord> =
            self.library(&token.access_token).await?.into_iter().filter(|r| r.namespace != "ue").collect();
        let catalog = self.catalog(&token.access_token, &records).await;

        let mut games = Vec::new();
        for r in &records {
            let Some(item) = catalog.get(&r.catalog_item_id) else {
                continue;
            };
            if !item.is_game() {
                continue;
            }
            let id = format!("{}%3A{}%3A{}", r.namespace, r.catalog_item_id, r.app_name);
            let launch =
                LaunchSpec::Uri { uri: format!("com.epicgames.launcher://apps/{id}?action=launch&silent=true") };
            let mut game = DiscoveredGame::new(&r.app_name, &item.title, launch);
            game.install = Some(LaunchSpec::Uri { uri: format!("com.epicgames.launcher://apps/{id}?action=install") });
            game.art = item.art();
            games.push(game);
        }
        Ok(OwnedSync { games, new_secret: Some(token.refresh_token) })
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    account_id: String,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LibraryPage {
    #[serde(default)]
    records: Vec<LibraryRecord>,
    response_metadata: Option<ResponseMetadata>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResponseMetadata {
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LibraryRecord {
    namespace: String,
    catalog_item_id: String,
    app_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogItem {
    title: String,
    #[serde(default)]
    key_images: Vec<KeyImage>,
    #[serde(default)]
    categories: Vec<Category>,
    main_game_item: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct KeyImage {
    #[serde(rename = "type")]
    kind: String,
    url: String,
}

#[derive(Deserialize)]
struct Category {
    path: String,
}

impl CatalogItem {
    fn is_game(&self) -> bool {
        self.main_game_item.is_none() && self.categories.iter().any(|c| c.path == "games")
    }

    fn art(&self) -> ArtHints {
        let pick = |types: &[&str]| -> Vec<ArtRef> {
            types
                .iter()
                .filter_map(|t| self.key_images.iter().find(|k| k.kind == *t))
                .map(|k| ArtRef::Url { url: k.url.clone() })
                .collect()
        };
        ArtHints {
            cover: pick(&["DieselGameBoxTall", "OfferImageTall"]),
            hero: pick(&["DieselGameBox", "OfferImageWide"]),
            logo: pick(&["DieselGameBoxLogo"]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_code_from_json_or_bare() {
        let code = "0123456789abcdef0123456789abcdef";
        assert_eq!(extract_code(code).as_deref(), Some(code));
        let json = format!(r#"{{"redirectUrl":"https://localhost","authorizationCode":"{code}","sid":null}}"#);
        assert_eq!(extract_code(&json).as_deref(), Some(code));
        assert_eq!(extract_code("nope"), None);
    }

    #[test]
    fn filters_dlc_and_picks_art() {
        let items: BTreeMap<String, CatalogItem> = serde_json::from_str(
            r#"{
              "a": {"title":"Hades","categories":[{"path":"games"}],
                    "keyImages":[{"type":"DieselGameBoxTall","url":"https://x/tall.jpg"},{"type":"DieselGameBox","url":"https://x/wide.jpg"}]},
              "b": {"title":"Hades DLC","categories":[{"path":"games"}],"mainGameItem":{"id":"a"}}
            }"#,
        )
        .unwrap();
        assert!(items["a"].is_game());
        assert!(!items["b"].is_game());
        let art = items["a"].art();
        assert_eq!(art.cover, vec![ArtRef::Url { url: "https://x/tall.jpg".into() }]);
        assert!(art.logo.is_empty());
    }

    #[test]
    fn login_url_is_encoded() {
        assert!(
            login_url().starts_with("https://www.epicgames.com/id/login?redirectUrl=https%3A%2F%2Fwww.epicgames.com")
        );
    }
}
