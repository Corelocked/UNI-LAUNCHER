//! Origin resolvers. Each returns `Ok(None)` when the origin simply has no
//! image (404, no key configured, no match) and `Err` for transient failures
//! that are worth retrying later.

use crate::{ArtCandidate, RunCtx};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use ugl_core::{ArtKind, ArtRef};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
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
        ArtRef::SteamTitleSearch { title } => {
            let Some(appid) = steam_title_appid(ctx, title).await? else {
                return Ok(None);
            };
            // Populate asset cache if this matched appid wasn't in the initial batch.
            let missing = !ctx.steam_assets.read().expect("asset cache lock").contains_key(&appid);
            if missing && let Ok(found) = steam_assets(&ctx.http, &[appid]).await {
                ctx.steam_assets.write().expect("asset cache lock").extend(found);
            }
            match steam_asset_url(ctx, appid, kind) {
                Some(url) => from_url(url).await,
                None => Ok(None),
            }
        }
        ArtRef::MinecraftVersion { version } => match crate::minecraft::image_url(ctx, version.as_deref(), kind).await?
        {
            Some(url) => from_url(url).await,
            None => Ok(None),
        },
        ArtRef::PageImage { page } => {
            if kind == ArtKind::Logo {
                return Ok(None);
            }
            let urls = page_image_urls(ctx, page).await?;
            for url in urls {
                // Share URLs often carry CDN resize parameters (e.g. w=1200&h=630);
                // the bare URL is usually the original, larger image.
                let bare = url.split_once('?').map(|(b, _)| b.to_string());
                for candidate in bare.into_iter().chain([url.clone()]) {
                    let Some(bytes) = get_image(&ctx.http, &candidate, None).await? else { continue };
                    let wide_enough = image::ImageReader::new(std::io::Cursor::new(&bytes))
                        .with_guessed_format()
                        .ok()
                        .and_then(|r| r.into_dimensions().ok())
                        .is_some_and(|(w, _)| w >= MIN_PAGE_IMAGE_WIDTH);
                    if wide_enough {
                        return Ok(Some((bytes, Some(candidate))));
                    }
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
            let Some(url) = sgdb_best_image_url(&ctx.http, key, game_id, kind).await? else {
                return Ok(None);
            };
            from_url(url).await
        }
    }
}

/// Interactive artwork search for a game slot: returns official Steam variants (free,
/// no key needed) plus highest-voted SteamGridDB candidates when a key is configured.
pub(crate) async fn search_candidates(
    http: &reqwest::Client,
    sgdb_key: Option<&str>,
    title: &str,
    steam_appid: Option<u32>,
    kind: ArtKind,
) -> Result<Vec<ArtCandidate>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    // 1. Official Steam assets (by known appid or free title search).
    let resolved_appid = match steam_appid {
        Some(id) => Some(id),
        None => search_steam_appid(http, title).await.ok().flatten(),
    };
    if let Some(appid) = resolved_appid
        && let Ok(map) = steam_assets(http, &[appid]).await
        && let Some(assets) = map.get(&appid)
    {
        for (url, label) in assets.all_urls(kind) {
            if seen.insert(url.clone()) {
                out.push(ArtCandidate {
                    thumb: url.clone(),
                    url,
                    source: "Steam".into(),
                    width: None,
                    height: None,
                    label: Some(label.into()),
                });
            }
        }
    }

    // 2. SteamGridDB community & official gallery (when API key is present).
    if let Some(key) = sgdb_key {
        let game_id = match resolved_appid {
            Some(id) => {
                sgdb_get::<SgdbGame>(http, key, &format!("/games/steam/{id}")).await.ok().flatten().map(|g| g.id)
            }
            None => None,
        };
        let game_id = match game_id {
            Some(id) => Some(id),
            None => {
                let term = url::form_urlencoded::byte_serialize(title.as_bytes()).collect::<String>();
                sgdb_get::<Vec<SgdbGame>>(http, key, &format!("/search/autocomplete/{term}"))
                    .await
                    .ok()
                    .flatten()
                    .and_then(|v| v.into_iter().next())
                    .map(|g| g.id)
            }
        };
        if let Some(gid) = game_id
            && let Ok(images) = sgdb_ranked_images(http, key, gid, kind).await
        {
            for img in images.into_iter().take(18) {
                if seen.insert(img.url.clone()) {
                    out.push(ArtCandidate {
                        thumb: img.thumb.unwrap_or_else(|| img.url.clone()),
                        url: img.url,
                        source: "SteamGridDB".into(),
                        width: img.width,
                        height: img.height,
                        label: img.style,
                    });
                }
            }
        }
    }

    Ok(out)
}

/// Download a remote https image URL (used for URL paste and artwork browser picks).
pub(crate) async fn download_image(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    get_image(http, url, None).await?.ok_or_else(|| "Image could not be downloaded (404, blocked, or too large)".into())
}

const MIN_PAGE_IMAGE_WIDTH: u32 = 800;
const MAX_PAGE: usize = 4 * 1024 * 1024;

/// Candidate share images (`og:image`, `twitter:image`) of an official https page.
async fn page_image_urls(ctx: &RunCtx, page: &str) -> Result<Vec<String>, String> {
    if let Some(hit) = ctx.mc.pages.lock().await.get(page) {
        return Ok(hit.clone());
    }
    let parsed = url::Url::parse(page).map_err(|e| format!("bad url {page}: {e}"))?;
    if parsed.scheme() != "https" {
        return Ok(Vec::new());
    }
    let resp = ctx.http.get(parsed).send().await.map_err(|e| e.to_string())?;
    let found = if resp.status().is_success() {
        let body = resp.bytes().await.map_err(|e| e.to_string())?;
        std::str::from_utf8(&body[..body.len().min(MAX_PAGE)]).ok().map(extract_meta_images).unwrap_or_default()
    } else if resp.status().is_server_error() {
        return Err(format!("HTTP {} for {page}", resp.status()));
    } else {
        Vec::new()
    };
    ctx.mc.pages.lock().await.insert(page.to_string(), found.clone());
    Ok(found)
}

fn extract_meta_images(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for key in [
        "property=\"og:image\"",
        "property=\"og:image:secure_url\"",
        "name=\"twitter:image\"",
        "property=\"twitter:image\"",
    ] {
        let mut rest = html;
        while let Some(at) = rest.find(key) {
            let prefix = &rest[..at];
            if let (Some(tag_start), Some(tag_end_rel)) = (prefix.rfind('<'), rest[at..].find('>')) {
                let tag = &rest[tag_start..at + tag_end_rel];
                if let Some(c) = tag.find("content=\"").map(|i| i + "content=\"".len())
                    && let Some(end) = tag[c..].find('"')
                {
                    let url = tag[c..c + end].replace("&amp;", "&").replace(' ', "%20");
                    if url.starts_with("https://") && !out.contains(&url) {
                        out.push(url);
                    }
                }
            }
            rest = &rest[at + key.len()..];
        }
    }
    out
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

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct SteamAssets {
    asset_url_format: Option<String>,
    library_capsule_2x: Option<String>,
    library_capsule: Option<String>,
    library_hero_2x: Option<String>,
    library_hero: Option<String>,
    library_logo_2x: Option<String>,
    library_logo: Option<String>,
    raw_page_background: Option<String>,
    page_background: Option<String>,
    main_capsule: Option<String>,
    header: Option<String>,
}

impl SteamAssets {
    fn format_url(&self, file: &str) -> Option<String> {
        let format = self.asset_url_format.as_ref()?;
        Some(format!("{STEAM_ASSET_BASE}{}", format.replace("${FILENAME}", file)))
    }

    pub(crate) fn url(&self, kind: ArtKind) -> Option<String> {
        let file = match kind {
            ArtKind::Cover => self
                .library_capsule_2x
                .as_ref()
                .or(self.library_capsule.as_ref())
                .or(self.main_capsule.as_ref())
                .or(self.header.as_ref()),
            ArtKind::Hero => self
                .library_hero_2x
                .as_ref()
                .or(self.library_hero.as_ref())
                .or(self.raw_page_background.as_ref())
                .or(self.page_background.as_ref())
                .or(self.main_capsule.as_ref())
                .or(self.header.as_ref()),
            ArtKind::Logo => self.library_logo_2x.as_ref().or(self.library_logo.as_ref()),
        }?;
        self.format_url(file)
    }

    /// All distinct Steam asset options for a slot (shown in the interactive artwork browser).
    pub(crate) fn all_urls(&self, kind: ArtKind) -> Vec<(String, &'static str)> {
        let candidates: &[(&Option<String>, &'static str)] = match kind {
            ArtKind::Cover => &[
                (&self.library_capsule_2x, "Library Cover HD"),
                (&self.library_capsule, "Library Cover"),
                (&self.main_capsule, "Store Capsule"),
                (&self.header, "Header"),
            ],
            ArtKind::Hero => &[
                (&self.library_hero_2x, "Library Hero HD"),
                (&self.library_hero, "Library Hero"),
                (&self.raw_page_background, "Store Key Art"),
                (&self.page_background, "Store Background"),
                (&self.main_capsule, "Store Capsule"),
                (&self.header, "Header"),
            ],
            ArtKind::Logo => &[(&self.library_logo_2x, "Logo HD"), (&self.library_logo, "Logo")],
        };
        let mut out = Vec::new();
        for (opt, label) in candidates {
            if let Some(file) = opt
                && let Some(u) = self.format_url(file)
                && !out.iter().any(|(existing, _)| existing == &u)
            {
                out.push((u, *label));
            }
        }
        out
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

#[derive(Deserialize)]
struct StoreSearchResponse {
    #[serde(default)]
    items: Vec<StoreSearchItem>,
}

#[derive(Deserialize)]
struct StoreSearchItem {
    id: u32,
    name: String,
    #[serde(rename = "type")]
    kind: Option<String>,
}

fn norm_title(s: &str) -> String {
    let clean: String = s.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' }).collect();
    let trimmed = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    trimmed.strip_prefix("the ").unwrap_or(&trimmed).to_string()
}

async fn steam_title_appid(ctx: &RunCtx, title: &str) -> Result<Option<u32>, String> {
    let key = norm_title(title);
    if key.len() < 2 {
        return Ok(None);
    }
    if let Some(hit) = ctx.steam_title_ids.lock().await.get(&key) {
        return Ok(*hit);
    }
    let found = search_steam_appid(&ctx.http, title).await?;
    ctx.steam_title_ids.lock().await.insert(key, found);
    Ok(found)
}

/// Match a game title against Steam's public Store Search API (no API key needed).
async fn search_steam_appid(http: &reqwest::Client, title: &str) -> Result<Option<u32>, String> {
    let target = norm_title(title);
    if target.len() < 2 {
        return Ok(None);
    }
    let resp = http
        .get("https://store.steampowered.com/api/storesearch/")
        .query(&[("term", title), ("l", "english"), ("cc", "US")])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let body: StoreSearchResponse = resp.json().await.map_err(|e| e.to_string())?;
    let apps: Vec<&StoreSearchItem> =
        body.items.iter().filter(|i| i.kind.as_deref().unwrap_or("app") == "app").collect();
    // Strict exact normalized match first.
    if let Some(exact) = apps.iter().find(|i| norm_title(&i.name) == target) {
        return Ok(Some(exact.id));
    }
    // Edition-tolerant match (e.g. "Control" matching "Control Ultimate Edition", excluding demos/soundtracks).
    let candidate = apps.iter().find(|i| {
        let n = norm_title(&i.name);
        if n.contains("soundtrack") || n.contains("demo") || n.contains("artbook") || n.contains("dlc") {
            return false;
        }
        n.starts_with(&format!("{target} ")) || target.starts_with(&format!("{n} "))
    });
    Ok(candidate.map(|i| i.id))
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

#[derive(Debug, Clone, Deserialize)]
struct SgdbImage {
    url: String,
    thumb: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    #[serde(default)]
    score: i64,
    #[serde(default)]
    upvotes: i64,
    style: Option<String>,
    #[serde(default)]
    epilepsy: bool,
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

fn sgdb_rank_score(img: &SgdbImage, kind: ArtKind) -> i64 {
    let mut s = img.score * 3 + img.upvotes * 2;
    if img.epilepsy {
        s -= 500;
    }
    let w = img.width.unwrap_or(0) as i64;
    let h = img.height.unwrap_or(0) as i64;
    match kind {
        ArtKind::Cover => {
            if w == 600 && h == 900 {
                s += 40;
            }
            if matches!(img.style.as_deref(), Some("alternate" | "official")) {
                s += 25;
            }
        }
        ArtKind::Hero => {
            if w >= 3840 {
                s += 60;
            } else if w >= 1920 {
                s += 35;
            }
            if matches!(img.style.as_deref(), Some("alternate" | "blurred" | "material")) {
                s += 15;
            }
        }
        ArtKind::Logo => {
            if w >= 800 {
                s += 30;
            }
            if matches!(img.style.as_deref(), Some("official" | "white")) {
                s += 35;
            }
        }
    }
    s
}

async fn sgdb_ranked_images(
    http: &reqwest::Client,
    key: &str,
    game_id: u64,
    kind: ArtKind,
) -> Result<Vec<SgdbImage>, String> {
    let path = match kind {
        ArtKind::Cover => {
            format!("/grids/game/{game_id}?dimensions=600x900&types=static&nsfw=false&humor=false&epilepsy=false")
        }
        ArtKind::Hero => format!("/heroes/game/{game_id}?types=static&nsfw=false&humor=false&epilepsy=false"),
        ArtKind::Logo => format!("/logos/game/{game_id}?types=static&nsfw=false&humor=false&epilepsy=false"),
    };
    let mut items = sgdb_get::<Vec<SgdbImage>>(http, key, &path).await?.unwrap_or_default();
    items.sort_by_key(|img| std::cmp::Reverse(sgdb_rank_score(img, kind)));
    Ok(items)
}

async fn sgdb_best_image_url(
    http: &reqwest::Client,
    key: &str,
    game_id: u64,
    kind: ArtKind,
) -> Result<Option<String>, String> {
    Ok(sgdb_ranked_images(http, key, game_id, kind).await?.into_iter().next().map(|i| i.url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_steam_asset_urls_preferring_2x_and_fallbacks() {
        let a = SteamAssets {
            asset_url_format: Some("steam/apps/3527290/${FILENAME}?t=1".into()),
            library_capsule_2x: Some("abc/library_600x900_2x.jpg".into()),
            library_capsule: Some("abc/library_600x900.jpg".into()),
            raw_page_background: Some("abc/page_bg_raw.jpg".into()),
            ..Default::default()
        };
        assert_eq!(
            a.url(ArtKind::Cover).as_deref(),
            Some(
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/3527290/abc/library_600x900_2x.jpg?t=1"
            )
        );
        assert_eq!(
            a.url(ArtKind::Hero).as_deref(),
            Some("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/3527290/abc/page_bg_raw.jpg?t=1")
        );
    }

    #[test]
    fn normalizes_titles_for_steam_matching() {
        assert_eq!(norm_title("The Witcher® 3: Wild Hunt"), "witcher 3 wild hunt");
        assert_eq!(norm_title("Cyberpunk 2077™"), "cyberpunk 2077");
    }

    #[test]
    fn extracts_multiple_meta_images() {
        let html = r#"<meta property="og:image" content="https://a.example/small.png"><meta name="twitter:image" content="https://a.example/big.jpg">"#;
        assert_eq!(extract_meta_images(html), vec!["https://a.example/small.png", "https://a.example/big.jpg"]);
    }
}
