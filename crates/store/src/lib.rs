//! Store browsing: what's free right now and what's new, from Steam and Epic.
//!
//! Read-only and anonymous. Everything comes from the public JSON the stores'
//! own websites load (no account, no cookies, no scraping of signed-in pages):
//!
//! * Steam: `api/featuredcategories` (specials, new releases, top sellers,
//!   coming soon) and, for free-to-keep promotions, the store search filtered
//!   to 100%-discounted items, each confirmed via `api/appdetails`.
//! * Epic (opt-in): `freeGamesPromotions`, the feed behind
//!   store.epicgames.com/free-games. It is undocumented, so the app only
//!   calls it when the user turns it on.
//!
//! Buying always happens in the store itself; this crate only builds links.
//! Images are downloaded and re-encoded here so the webview never contacts
//! the stores' CDNs directly.

mod discover;
mod epic;
mod images;
mod steam;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub use discover::{DiscoverPage, DiscoverQuery, DiscoverSort, PriceFilter, Recommendations, Seed};
pub use images::{cache_images, cache_item_images, prune_images};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoreId {
    Steam,
    Epic,
}

impl StoreId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::Epic => "epic",
        }
    }
}

/// Where an item's store page is. Only these shapes are ever opened, so the
/// UI can't be used to open arbitrary URLs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoreLink {
    SteamApp {
        appid: u32,
    },
    EpicProduct {
        slug: String,
    },
    /// Epic's free-games page (mystery games have no product page yet).
    EpicFreeGames,
}

impl StoreLink {
    pub fn store(&self) -> StoreId {
        match self {
            Self::SteamApp { .. } => StoreId::Steam,
            _ => StoreId::Epic,
        }
    }

    /// The page in a web browser.
    pub fn web_url(&self) -> Result<String, String> {
        Ok(match self {
            Self::SteamApp { appid } => format!("https://store.steampowered.com/app/{appid}/"),
            Self::EpicProduct { slug } => format!("https://store.epicgames.com/p/{}", valid_slug(slug)?),
            Self::EpicFreeGames => "https://store.epicgames.com/free-games".into(),
        })
    }

    /// The page inside the store's own launcher, where the user is signed in.
    pub fn launcher_url(&self) -> Result<Option<String>, String> {
        Ok(match self {
            Self::SteamApp { appid } => Some(format!("steam://store/{appid}")),
            Self::EpicProduct { slug } => Some(format!("com.epicgames.launcher://store/p/{}", valid_slug(slug)?)),
            Self::EpicFreeGames => None,
        })
    }
}

/// Product slugs are lowercase words joined by '-' (sometimes with a '/').
fn valid_slug(slug: &str) -> Result<&str, String> {
    let ok = !slug.is_empty()
        && slug.len() <= 120
        && !slug.starts_with(['/', '-'])
        && !slug.contains("..")
        && slug.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/'));
    if ok { Ok(slug) } else { Err(format!("invalid store slug {slug:?}")) }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    /// ISO 4217 code, e.g. "USD".
    pub currency: String,
    /// In minor units (cents).
    pub original: i64,
    #[serde(rename = "final")]
    pub final_: i64,
    pub discount_percent: u8,
    /// The store's own formatting (e.g. "$38.99"), when it gives no currency
    /// code (Steam's store-browse API). The UI prefers these when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formatted_final: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formatted_original: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreItem {
    pub store: StoreId,
    pub id: String,
    pub title: String,
    pub link: StoreLink,
    /// Remote https image (wide), before caching.
    pub image_url: Option<String>,
    /// Local cached WebP, set by [`cache_images`].
    pub image: Option<String>,
    pub price: Option<Price>,
    /// Free-to-keep window (unix seconds). `free_from` in the future = upcoming.
    pub free_from: Option<i64>,
    pub free_until: Option<i64>,
    /// When a (non-free) discount ends.
    pub discount_until: Option<i64>,
    /// Extra facts shown when browsing (search, genres, recommendations).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<ItemDetails>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemDetails {
    pub description: Option<String>,
    /// Top user tags, most voted first ("RPG", "Story Rich", ...).
    pub tags: Vec<String>,
    pub review: Option<Review>,
    /// Release date (unix seconds).
    pub released: Option<i64>,
    pub coming_soon: bool,
    pub free_to_play: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub percent_positive: u8,
    pub count: u64,
    /// Steam's wording, e.g. "Very Positive".
    pub label: String,
}

impl StoreItem {
    /// Stable key for "have we told the user about this free game yet".
    pub fn key(&self) -> String {
        format!("{}:{}", self.store.as_str(), self.id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shelf {
    /// "specials" | "new_releases" | "top_sellers" | "coming_soon"
    pub id: String,
    pub title: String,
    pub items: Vec<StoreItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StoreFeed {
    pub fetched_at: i64,
    /// Free to keep now, then upcoming (both stores), soonest-ending first.
    pub free: Vec<StoreItem>,
    pub steam: Vec<Shelf>,
    /// Whether the Epic feed was included in this fetch.
    pub epic_included: bool,
    /// Store region the prices are for (e.g. "PH"), when known.
    #[serde(default)]
    pub country: Option<String>,
    /// Per-source problems, worded for the user ("Epic: timed out").
    pub errors: Vec<String>,
}

pub struct StoreClient {
    http: reqwest::Client,
    /// Steam tag names by id, loaded on first use.
    tags: tokio::sync::OnceCell<std::collections::HashMap<u32, String>>,
}

impl Default for StoreClient {
    fn default() -> Self {
        Self::new()
    }
}

impl StoreClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("UniLauncher/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .expect("reqwest client");
        Self { http, tags: tokio::sync::OnceCell::new() }
    }

    /// Fetch everything. A failing source is reported in `errors`; the rest
    /// still comes back.
    /// `country` is an ISO 3166 two-letter code for prices and regional
    /// availability; without it the stores guess from the IP (inconsistently).
    pub async fn fetch(&self, include_epic: bool, country: Option<&str>, now: i64) -> StoreFeed {
        let mut feed = StoreFeed { fetched_at: now, epic_included: include_epic, ..Default::default() };
        let cc = clean_country(country);
        feed.country = cc.clone();
        let cc = cc.as_deref();

        let (featured, steam_free, epic) =
            tokio::join!(steam::featured(&self.http, cc), steam::free_games(&self.http, cc), async {
                if include_epic { Some(epic::free_games(&self.http, cc, now).await) } else { None }
            });

        let mut discount_ends = std::collections::HashMap::new();
        match featured {
            Ok(shelves) => {
                for item in shelves.iter().flat_map(|s| &s.items) {
                    if let (StoreLink::SteamApp { appid }, Some(t)) = (&item.link, item.discount_until) {
                        discount_ends.insert(*appid, t);
                    }
                }
                feed.steam = shelves;
            }
            Err(e) => feed.errors.push(format!("Steam store lists: {e}")),
        }
        match steam_free {
            Ok(mut items) => {
                for item in &mut items {
                    if let StoreLink::SteamApp { appid } = item.link {
                        item.free_until = discount_ends.get(&appid).copied();
                    }
                }
                feed.free.extend(items);
            }
            Err(e) => feed.errors.push(format!("Steam free games: {e}")),
        }
        match epic {
            Some(Ok(items)) => feed.free.extend(items),
            Some(Err(e)) => feed.errors.push(format!("Epic free games: {e}")),
            None => {}
        }
        // Free now first (ending soonest first), then upcoming by start.
        feed.free.sort_by_key(|i| {
            let upcoming = i.free_from.is_some_and(|f| f > now);
            (upcoming, if upcoming { i.free_from } else { i.free_until }.unwrap_or(i64::MAX))
        });
        feed
    }

    async fn tag_names(&self) -> std::collections::HashMap<u32, String> {
        match self.tags.get_or_try_init(|| discover::tag_names(&self.http)).await {
            Ok(names) => names.clone(),
            Err(e) => {
                // Not cached, so the next call retries; items just show no tags.
                tracing::debug!("steam tag list: {e}");
                Default::default()
            }
        }
    }

    /// Search or browse the Steam store (games only).
    pub async fn discover(&self, query: &DiscoverQuery, country: Option<&str>) -> Result<DiscoverPage, String> {
        let cc = clean_country(country);
        let names = self.tag_names().await;
        discover::search(&self.http, &names, query, cc.as_deref()).await
    }

    /// The Steam app id of a game sold elsewhere, by exact title.
    pub async fn find_steam_appid(&self, title: &str) -> Result<Option<u32>, String> {
        discover::find_appid(&self.http, title).await
    }

    /// Games like the ones in `seeds`, skipping `exclude`d app ids (already owned).
    pub async fn recommend(
        &self,
        seeds: &[Seed],
        exclude: &std::collections::HashSet<u32>,
        country: Option<&str>,
    ) -> Result<Recommendations, String> {
        let cc = clean_country(country);
        let names = self.tag_names().await;
        discover::recommend(&self.http, &names, seeds, exclude, cc.as_deref()).await
    }

    pub async fn wishlist(&self, ids: &[u32], country: Option<&str>) -> Result<Vec<StoreItem>, String> {
        discover::details(&self.http, &Default::default(), ids, clean_country(country).as_deref(), 0).await
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }
}

/// A two-letter region code, uppercased; anything else is dropped.
fn clean_country(country: Option<&str>) -> Option<String> {
    country.filter(|c| c.len() == 2 && c.chars().all(|ch| ch.is_ascii_alphabetic())).map(str::to_ascii_uppercase)
}

/// Read a feed saved by [`save_feed`].
pub fn load_feed(path: &Path) -> Option<StoreFeed> {
    let raw = std::fs::read(path).ok()?;
    serde_json::from_slice(&raw).ok()
}

pub fn save_feed(path: &Path, feed: &StoreFeed) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp: PathBuf = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(feed)?)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_built_only_from_safe_parts() {
        let steam = StoreLink::SteamApp { appid: 1086940 };
        assert_eq!(steam.web_url().unwrap(), "https://store.steampowered.com/app/1086940/");
        assert_eq!(steam.launcher_url().unwrap().unwrap(), "steam://store/1086940");
        let epic = StoreLink::EpicProduct { slug: "demonic-mahjong-b2778d".into() };
        assert_eq!(epic.web_url().unwrap(), "https://store.epicgames.com/p/demonic-mahjong-b2778d");
        for bad in ["", "../x", "a b", "x?y=1", "/etc", "a\\b", "x#y"] {
            assert!(StoreLink::EpicProduct { slug: bad.into() }.web_url().is_err(), "{bad}");
        }
        assert_eq!(StoreLink::EpicFreeGames.launcher_url().unwrap(), None);
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn discovers_and_recommends_live() {
        let client = StoreClient::new();
        let q = DiscoverQuery { tags: vec![122], sort: DiscoverSort::TopSellers, ..Default::default() };
        let page = client.discover(&q, Some("us")).await.unwrap();
        for i in &page.items {
            let d = i.details.as_ref().unwrap();
            println!(
                "{} {:?} {:?} {:?}",
                i.title,
                i.price.as_ref().and_then(|p| p.formatted_final.clone()),
                d.tags,
                d.review
            );
        }
        assert!(page.items.len() >= 10 && page.next.is_some());
        assert!(page.items.iter().all(|i| i.image_url.is_some()));

        let term = client.discover(&DiscoverQuery { term: "hollow knight".into(), ..Default::default() }, None).await;
        assert_eq!(term.unwrap().items[0].title, "Hollow Knight");

        // Someone who plays Baldur's Gate 3 a lot and Hades a little.
        let seeds = [
            Seed { appid: 1086940, title: "Baldur's Gate 3".into(), weight: 10.0 },
            Seed { appid: 1145360, title: "Hades".into(), weight: 2.0 },
        ];
        let recs = client.recommend(&seeds, &[1086940, 1145360].into(), Some("us")).await.unwrap();
        println!("tags {:?} based on {:?}", recs.tags, recs.based_on);
        for i in &recs.items {
            println!("  {}", i.title);
        }
        assert!(recs.items.len() >= 10 && !recs.tags.is_empty());
        assert!(recs.items.iter().all(|i| i.id != "1086940"));
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn fetches_live_feed() {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let feed = StoreClient::new().fetch(true, Some("us"), now).await;
        println!("errors: {:?}", feed.errors);
        for i in &feed.free {
            println!("FREE {:?} {} {:?}..{:?} {:?}", i.store, i.title, i.free_from, i.free_until, i.price);
        }
        for s in &feed.steam {
            println!("{}: {}", s.title, s.items.len());
        }
        assert!(feed.errors.is_empty());
        assert!(feed.steam.iter().any(|s| !s.items.is_empty()));
    }
}
