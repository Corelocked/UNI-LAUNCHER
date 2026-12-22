//! Origin resolvers. Each returns `Ok(None)` when the origin simply has no
//! image (404, no key configured, no match) and `Err` for transient failures
//! that are worth retrying later.

use crate::RunCtx;
use serde::Deserialize;
use std::collections::HashMap;
use ugl_core::{ArtKind, ArtRef};

const MAX_BYTES: u64 = 12 * 1024 * 1024;
const STEAM_ASSET_BASE: &str = "https://shared.akamai.steamstatic.com/store_item_assets/";
const SGDB_API: &str = "https://www.steamgriddb.com/api/v2";

/// Image bytes plus the public https URL they came from (None for local files).
pub(crate) type Fetched = (Vec<u8>, Option<String>);

pub(crate) async fn fetch(ctx: &RunCtx, origin: &ArtRef, kind: ArtKind) -> Result<Option<Fetched>, String> {
    let from_url = |url: String| async move { Ok(get_image(&ctx.http, &url, None).await?.map(|b| (b, Some(url)))) };
    match origin {
        ArtRef::File { path } => match tokio::fs::read(path).await {
            Ok(bytes) => Ok(Some((bytes, None))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", path.display())),
        },
        ArtRef::Url { url } => from_url(url.clone()).await,
        ArtRef::SteamStore { appid } => match steam_asset_url(ctx, *appid, kind) {
            Some(url) => from_url(url).await,
            None => Ok(None),
        },
        ArtRef::MinecraftVersion { version } => match crate::minecraft::image_url(ctx, version.as_deref(), kind).await?
        {
            Some(url) => from_url(url).await,
            None => Ok(None),
        },
        ArtRef::PageImage { page } => {
            if kind == ArtKind::Logo {
                return Ok(None);
            }
            let Some(url) = page_image_url(ctx, page).await? else { return Ok(None) };
            // Share URLs often carry CDN resize parameters (e.g. w=1200&h=630);
            // the bare URL is usually the original, larger image.
            let bare = url.split_once('?').map(|(b, _)| b.to_string());
            for candidate in bare.into_iter().chain([url.clone()]) {
                let Some(bytes) = get_image(&ctx.http, &candidate, None).await? else { continue };
                // Some sites share only a small logo; that is worse than no art.
                let wide_enough = image::ImageReader::new(std::io::Cursor::new(&bytes))
                    .with_guessed_format()
                    .ok()
                    .and_then(|r| r.into_dimensions().ok())
                    .is_some_and(|(w, _)| w >= MIN_PAGE_IMAGE_WIDTH);
                if wide_enough {
                    return Ok(Some((bytes, Some(candidate))));
                }
            }
            Ok(None)
        }
        ArtRef::SteamGridDb { title, steam_appid } => {
            let Some(key) = ctx.sgdb_key.as_deref() else {
                return Ok(None);
            };
            let Some(game_id) = sgdb_game_id(ctx, key, title, *steam_appid).await? else {
                return Ok(None);
            };
            let Some(url) = sgdb_image_url(&ctx.http, key, game_id, kind).await? else {
                return Ok(None);
            };
            from_url(url).await
        }
    }
}

const MIN_PAGE_IMAGE_WIDTH: u32 = 800;
const MAX_PAGE: usize = 4 * 1024 * 1024;

/// The `og:image` of an official https page (fetched once per run per page).
async fn page_image_url(ctx: &RunCtx, page: &str) -> Result<Option<String>, String> {
    if let Some(hit) = ctx.mc.pages.lock().await.get(page) {
        return Ok(hit.clone());
    }
    let parsed = url::Url::parse(page).map_err(|e| format!("bad url {page}: {e}"))?;
    if parsed.scheme() != "https" {
        return Ok(None);
    }
    let resp = ctx.http.get(parsed).send().await.map_err(|e| e.to_string())?;
    let found = if resp.status().is_success() {
        let body = resp.bytes().await.map_err(|e| e.to_string())?;
        std::str::from_utf8(&body[..body.len().min(MAX_PAGE)])
            .ok()
            .and_then(crate::minecraft::og_image)
            .filter(|u| u.starts_with("https://"))
    } else if resp.status().is_server_error() {
        return Err(format!("HTTP {} for {page}", resp.status()));
    } else {
        None
    };
    ctx.mc.pages.lock().await.insert(page.to_string(), found.clone());
    Ok(found)
}

/// Public Steam CDN URL for an app's asset, if the batch lookup found one.
pub(crate) fn steam_asset_url(ctx: &RunCtx, appid: u32, kind: ArtKind) -> Option<String> {
    ctx.steam_assets.read().expect("asset cache lock").get(&appid).and_then(|a| a.url(kind))
}

async fn get_image(http: &reqwest::Client, url: &str, bearer: Option<&str>) -> Result<Option<Vec<u8>>, String> {
    let parsed = url::Url::parse(url).map_err(|e| format!("bad url {url}: {e}"))?;
    if parsed.scheme() != "https" {
        return Ok(None);
    }
    let mut req = http.get(parsed);
    if let Some(token) = bearer {
        req = req.bearer_auth(token);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::FORBIDDEN {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(format!("HTTP {status} for {url}"));
    }
    if resp.content_length().is_some_and(|n| n > MAX_BYTES) {
        return Ok(None);
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Ok(None);
    }
    Ok(Some(bytes.to_vec()))
}

// ---------- Steam store assets ----------

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SteamAssets {
    asset_url_format: Option<String>,
    library_capsule: Option<String>,
    library_hero: Option<String>,
    /// 3840x1240; `library_hero` is 1920x620.
    library_hero_2x: Option<String>,
    library_logo: Option<String>,
}

impl SteamAssets {
    pub(crate) fn url(&self, kind: ArtKind) -> Option<String> {
        let file = match kind {
            ArtKind::Cover => self.library_capsule.as_ref(),
            ArtKind::Hero => self.library_hero_2x.as_ref().or(self.library_hero.as_ref()),
            ArtKind::Logo => self.library_logo.as_ref(),
        }?;
        let format = self.asset_url_format.as_ref()?;
        Some(format!("{STEAM_ASSET_BASE}{}", format.replace("${FILENAME}", file)))
    }
}

#[derive(Deserialize)]
struct GetItemsResponse {
    response: GetItemsInner,
}

#[derive(Deserialize)]
struct GetItemsInner {
    #[serde(default)]
    store_items: Vec<StoreItem>,
}

#[derive(Deserialize)]
struct StoreItem {
    appid: Option<u32>,
    assets: Option<SteamAssets>,
}

/// Resolve current (hashed) library asset paths via Steam's public
/// `IStoreBrowseService/GetItems`, 100 apps per request. No API key needed.
pub(crate) async fn steam_assets(http: &reqwest::Client, appids: &[u32]) -> Result<HashMap<u32, SteamAssets>, String> {
    let mut out = HashMap::new();
    for chunk in appids.chunks(100) {
        let input = serde_json::json!({
            "ids": chunk.iter().map(|id| serde_json::json!({ "appid": id })).collect::<Vec<_>>(),
            "context": { "language": "english", "country_code": "US" },
            "data_request": { "include_assets": true }
        });
        let resp = http
            .get("https://api.steampowered.com/IStoreBrowseService/GetItems/v1/")
            .query(&[("input_json", input.to_string())])
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("Steam GetItems HTTP {}", resp.status()));
        }
        let body: GetItemsResponse = resp.json().await.map_err(|e| e.to_string())?;
        for item in body.response.store_items {
            if let (Some(appid), Some(assets)) = (item.appid, item.assets) {
                out.insert(appid, assets);
            }
        }
    }
    Ok(out)
}

// ---------- SteamGridDB ----------

#[derive(Deserialize)]
struct SgdbResponse<T> {
    success: bool,
    data: Option<T>,
}

#[derive(Deserialize)]
struct SgdbGame {
    id: u64,
}

#[derive(Deserialize)]
struct SgdbImage {
    url: String,
}

async fn sgdb_get<T: for<'de> Deserialize<'de>>(
    http: &reqwest::Client,
    key: &str,
    path: &str,
) -> Result<Option<T>, String> {
    let resp = http.get(format!("{SGDB_API}{path}")).bearer_auth(key).send().await.map_err(|e| e.to_string())?;
    match resp.status() {
        s if s == reqwest::StatusCode::NOT_FOUND => return Ok(None),
        s if s == reqwest::StatusCode::UNAUTHORIZED => {
            return Err("SteamGridDB rejected the API key".into());
        }
        s if !s.is_success() => return Err(format!("SteamGridDB HTTP {s}")),
        _ => {}
    }
    let body: SgdbResponse<T> = resp.json().await.map_err(|e| e.to_string())?;
    Ok(if body.success { body.data } else { None })
}

async fn sgdb_game_id(ctx: &RunCtx, key: &str, title: &str, steam_appid: Option<u32>) -> Result<Option<u64>, String> {
    let cache_key = match steam_appid {
        Some(id) => format!("steam:{id}"),
        None => format!("title:{}", title.to_lowercase()),
    };
    if let Some(hit) = ctx.sgdb_ids.lock().await.get(&cache_key) {
        return Ok(*hit);
    }
    let id = match steam_appid {
        Some(appid) => sgdb_get::<SgdbGame>(&ctx.http, key, &format!("/games/steam/{appid}")).await?.map(|g| g.id),
        None => {
            let term = url::form_urlencoded::byte_serialize(title.as_bytes()).collect::<String>();
            sgdb_get::<Vec<SgdbGame>>(&ctx.http, key, &format!("/search/autocomplete/{term}"))
                .await?
                .and_then(|v| v.into_iter().next())
                .map(|g| g.id)
        }
    };
    ctx.sgdb_ids.lock().await.insert(cache_key, id);
    Ok(id)
}

async fn sgdb_image_url(
    http: &reqwest::Client,
    key: &str,
    game_id: u64,
    kind: ArtKind,
) -> Result<Option<String>, String> {
    let path = match kind {
        ArtKind::Cover => {
            format!("/grids/game/{game_id}?dimensions=600x900&types=static&nsfw=false&humor=false")
        }
        ArtKind::Hero => format!("/heroes/game/{game_id}?types=static&nsfw=false&humor=false"),
        ArtKind::Logo => format!("/logos/game/{game_id}?types=static&nsfw=false&humor=false"),
    };
    Ok(sgdb_get::<Vec<SgdbImage>>(http, key, &path).await?.and_then(|v| v.into_iter().next()).map(|i| i.url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_steam_asset_urls() {
        let a = SteamAssets {
            asset_url_format: Some("steam/apps/3527290/${FILENAME}?t=1".into()),
            library_capsule: Some("abc/library_600x900.jpg".into()),
            library_hero: None,
            library_hero_2x: None,
            library_logo: None,
        };
        assert_eq!(
            a.url(ArtKind::Cover).as_deref(),
            Some(
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/3527290/abc/library_600x900.jpg?t=1"
            )
        );
        assert_eq!(a.url(ArtKind::Hero), None);
    }

    /// Hits Riot's site; run with `--ignored`.
    #[tokio::test]
    #[ignore = "network"]
    async fn resolves_live_page_image() {
        let http = reqwest::Client::builder().user_agent("UniLauncher-test").build().unwrap();
        let ctx = RunCtx {
            http,
            sgdb_key: None,
            steam_assets: Default::default(),
            sgdb_ids: Default::default(),
            mc: Default::default(),
        };
        let tft = ArtRef::PageImage { page: "https://teamfighttactics.leagueoflegends.com/en-us/".into() };
        let (bytes, url) = fetch(&ctx, &tft, ArtKind::Hero).await.unwrap().expect("TFT key art");
        eprintln!("{url:?} {} bytes", bytes.len());
        // Valorant's page shares a 128 px logo: rejected as too small.
        let val = ArtRef::PageImage { page: "https://playvalorant.com/en-us/".into() };
        assert!(fetch(&ctx, &val, ArtKind::Hero).await.unwrap().is_none());
    }
}
