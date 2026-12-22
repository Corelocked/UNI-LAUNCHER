//! Store page backend: keeps the Steam/Epic feed cached on disk, refreshes it
//! in the background and announces newly free games.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::Mutex;
use ugl_core::library::{Library, setting_keys};
use ugl_core::util::unix_now;
use ugl_store::{DiscoverPage, DiscoverQuery, Recommendations, Seed, StoreClient, StoreFeed};

pub const EVENT_STORE_UPDATED: &str = "store://updated";

/// A feed older than this is refetched when the page opens or in the background.
const STALE_SECS: i64 = 4 * 3600;
/// How often the background loop checks for staleness.
const TICK: Duration = Duration::from_secs(30 * 60);
/// Delay before the first background check, so startup stays quiet.
const STARTUP_DELAY: Duration = Duration::from_secs(45);
/// Recommendations are recomputed after this long (or on request).
const RECS_STALE_SECS: i64 = 6 * 3600;
/// Search-result images unused for this long are deleted.
const DISCOVER_IMAGE_AGE: Duration = Duration::from_secs(14 * 86400);
/// Most-played games used to work out the user's taste.
const MAX_SEEDS: usize = 20;
/// Of those, games from other stores looked up on Steam by title (one request each).
const MAX_TITLE_LOOKUPS: usize = 8;

#[derive(serde::Deserialize)]
struct Wish {
    appid: u32,
    target: Option<i64>,
    country: Option<String>,
}

pub struct StoreService {
    library: Arc<Library>,
    client: StoreClient,
    feed_path: PathBuf,
    image_dir: PathBuf,
    feed: Mutex<Option<StoreFeed>>,
    /// Held during a fetch so concurrent requests share one.
    fetching: Mutex<()>,
    /// Images for search results and recommendations (kept apart from the
    /// feed's, which are pruned to exactly what the feed shows).
    discover_dir: PathBuf,
    /// Recommendations with the time and region they were made for.
    recs: Mutex<Option<(i64, Option<String>, Recommendations)>>,
}

impl StoreService {
    pub fn new(library: Arc<Library>, cache_dir: &std::path::Path) -> Arc<Self> {
        let dir = cache_dir.join("store");
        let feed_path = dir.join("feed.json");
        let cached = ugl_store::load_feed(&feed_path);
        Arc::new(Self {
            library,
            client: StoreClient::new(),
            feed_path,
            image_dir: dir.join("images"),
            feed: Mutex::new(cached),
            fetching: Mutex::new(()),
            discover_dir: dir.join("discover"),
            recs: Mutex::new(None),
        })
    }

    pub fn image_dir(&self) -> &std::path::Path {
        &self.image_dir
    }

    pub fn discover_dir(&self) -> &std::path::Path {
        &self.discover_dir
    }

    /// Search or browse the Steam store.
    pub async fn discover(&self, query: &DiscoverQuery) -> Result<DiscoverPage, String> {
        let country = self.country().await;
        let mut page = self.client.discover(query, country.as_deref()).await?;
        ugl_store::cache_item_images(self.client.http(), page.items.iter_mut(), &self.discover_dir).await;
        Ok(page)
    }

    /// Games like the ones the user plays most, minus ones they already have.
    pub async fn recommendations(&self, force: bool) -> Result<Recommendations, String> {
        let country = self.country().await;
        let mut cached = self.recs.lock().await;
        if !force
            && let Some((at, cc, recs)) = cached.as_ref()
            && unix_now() - at < RECS_STALE_SECS
            && *cc == country
        {
            return Ok(recs.clone());
        }
        let games = self.library.list().await.map_err(|e| e.to_string())?;
        let (seeds, exclude) = self.taste_seeds(&games).await;
        let mut recs = self.client.recommend(&seeds, &exclude, country.as_deref()).await?;
        ugl_store::cache_item_images(self.client.http(), recs.items.iter_mut(), &self.discover_dir).await;
        *cached = Some((unix_now(), country, recs.clone()));
        Ok(recs)
    }

    /// The most-played (and favorite) games as Steam apps, and every Steam
    /// app the user already has.
    async fn taste_seeds(&self, games: &[ugl_core::library::GameView]) -> (Vec<Seed>, HashSet<u32>) {
        let steam_id = |g: &ugl_core::library::GameView| {
            g.sources
                .iter()
                .find(|s| s.platform == ugl_core::PlatformId::Steam)
                .and_then(|s| s.platform_game_id.parse::<u32>().ok())
        };
        let mut exclude: HashSet<u32> = games.iter().filter_map(steam_id).collect();
        let mut ranked: Vec<(&ugl_core::library::GameView, f64)> = games
            .iter()
            .filter(|g| !g.hidden)
            .map(|g| {
                let hours = g.playtime_secs.unwrap_or(0) as f64 / 3600.0;
                (g, (1.0 + hours).ln() + if g.favorite { 1.5 } else { 0.0 })
            })
            .filter(|(_, w)| *w > 0.05)
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut seeds = Vec::new();
        let mut lookups = 0;
        for (game, weight) in ranked.into_iter().take(MAX_SEEDS) {
            let appid = match steam_id(game) {
                Some(id) => Some(id),
                // Modpacks and Minecraft instances aren't games on Steam.
                None if game.sources.iter().any(|s| {
                    matches!(
                        s.platform,
                        ugl_core::PlatformId::Curseforge
                            | ugl_core::PlatformId::Oneclient
                            | ugl_core::PlatformId::Minecraft
                    )
                }) =>
                {
                    None
                }
                None if lookups < MAX_TITLE_LOOKUPS => {
                    lookups += 1;
                    self.client.find_steam_appid(&game.title).await.unwrap_or_else(|e| {
                        tracing::debug!("steam lookup for {}: {e}", game.title);
                        None
                    })
                }
                None => None,
            };
            if let Some(appid) = appid {
                exclude.insert(appid);
                seeds.push(Seed { appid, title: game.title.clone(), weight });
            }
        }
        (seeds, exclude)
    }

    /// The region chosen on the Store page, else the OS region.
    async fn country(&self) -> Option<String> {
        let chosen: String = self.library.setting(setting_keys::STORE_COUNTRY, String::new()).await;
        if chosen.len() == 2 && chosen.chars().all(|c| c.is_ascii_alphabetic()) {
            return Some(chosen.to_ascii_uppercase());
        }
        region()
    }

    async fn epic_enabled(&self) -> bool {
        self.library.setting(setting_keys::STORE_EPIC_FREE, false).await
    }

    /// The cached feed, refetched first when missing, stale, or fetched with
    /// a different Epic setting (or when `force`).
    pub async fn feed(&self, app: &AppHandle, force: bool) -> StoreFeed {
        let epic = self.epic_enabled().await;
        if !force && let Some(f) = self.fresh(epic).await {
            return f;
        }
        let before = self.feed.lock().await.as_ref().map(|f| f.fetched_at);
        let _guard = self.fetching.lock().await;
        // Preferences may change during another fetch. Only reuse a matching feed.
        let epic = self.epic_enabled().await;
        let country = self.country().await;
        if let Some(f) = self.feed.lock().await.clone()
            && Some(f.fetched_at) != before
            && f.epic_included == epic
            && f.country == country
        {
            return f;
        }
        let mut feed = self.client.fetch(epic, country.as_deref(), unix_now()).await;
        let nothing = feed.free.is_empty() && feed.steam.iter().all(|s| s.items.is_empty());
        if nothing && !feed.errors.is_empty() {
            // Offline: keep showing what we had, with the error.
            if let Some(mut old) =
                self.feed.lock().await.clone().filter(|f| f.country == country && f.epic_included == epic)
            {
                old.errors = feed.errors;
                return old;
            }
            return feed;
        }
        ugl_store::cache_images(self.client.http(), &mut feed, &self.image_dir).await;
        if let Err(e) = ugl_store::save_feed(&self.feed_path, &feed) {
            tracing::warn!("could not save store feed: {e}");
        }
        *self.feed.lock().await = Some(feed.clone());
        self.announce_new_free(app, &feed).await;
        if let Err(e) = self.check_targets(app, country.as_deref()).await {
            tracing::warn!("wishlist refresh failed: {e}");
        }
        let _ = app.emit(EVENT_STORE_UPDATED, ());
        feed
    }

    async fn check_targets(&self, app: &AppHandle, country: Option<&str>) -> Result<(), String> {
        let wishes: Vec<Wish> = self.library.setting("ui:wishlist", vec![]).await;
        let ids: Vec<_> =
            wishes.iter().filter(|w| w.country.as_deref() == country && w.target.is_some()).map(|w| w.appid).collect();
        let mut notified: std::collections::BTreeMap<String, i64> =
            self.library.setting("store:price_hits", Default::default()).await;
        if ids.is_empty() && notified.is_empty() {
            return Ok(());
        }
        let items = self.client.wishlist(&ids, country).await?;
        let notify = self.library.setting(setting_keys::STORE_NOTIFY_WISHLIST, true).await;
        let key = |id: u32| format!("{}:{id}", country.unwrap_or_default());
        notified.retain(|id, _| ids.iter().any(|i| key(*i) == *id));
        let mut prices = std::collections::BTreeMap::new();
        for item in items {
            let ugl_store::StoreLink::SteamApp { appid } = item.link else { continue };
            let Some(price) = item.price else { continue };
            let Some(target) = wishes.iter().find(|w| w.appid == appid).and_then(|w| w.target) else { continue };
            if price.final_ > target {
                notified.remove(&key(appid));
            } else if notify && notified.get(&key(appid)) != Some(&target) {
                let label =
                    price.formatted_final.clone().unwrap_or_else(|| format!("{:.2}", price.final_ as f64 / 100.0));
                app.notification()
                    .builder()
                    .title("Wishlist price reached")
                    .body(format!("{} is now {label} on Steam", item.title))
                    .show()
                    .map_err(|e| e.to_string())?;
                notified.insert(key(appid), target);
            }
            prices.insert(key(appid), price);
        }
        self.library.set_setting("store:price_hits", &notified).await.map_err(|e| e.to_string())?;
        self.library.set_setting("store:wish_prices", &prices).await.map_err(|e| e.to_string())?;
        let _ = app.emit(crate::commands::EVENT_SETTINGS_CHANGED, ());
        Ok(())
    }

    async fn fresh(&self, epic: bool) -> Option<StoreFeed> {
        let f = self.feed.lock().await.clone()?;
        (unix_now() - f.fetched_at < STALE_SECS && f.epic_included == epic && f.country == self.country().await)
            .then_some(f)
    }

    /// Desktop notification for games that became free since we last looked.
    /// The very first fetch only records what's free, so nothing is announced
    /// that the user hasn't had a chance to see yet.
    async fn announce_new_free(&self, app: &AppHandle, feed: &StoreFeed) {
        let now = unix_now();
        let free_now: Vec<_> = feed
            .free
            .iter()
            .filter(|i| i.free_from.is_none_or(|f| f <= now) && i.free_until.is_none_or(|t| t > now))
            .collect();
        let seen: Option<Vec<String>> = self.library.setting(setting_keys::STORE_SEEN_FREE, None).await;
        let keys: Vec<String> = free_now.iter().map(|i| i.key()).collect();
        if let Err(e) = self.library.set_setting(setting_keys::STORE_SEEN_FREE, &keys).await {
            tracing::warn!("could not record seen free games: {e}");
        }
        let Some(seen) = seen else {
            return;
        };
        let new: Vec<_> = free_now.into_iter().filter(|i| !seen.contains(&i.key())).collect();
        if new.is_empty() || !self.library.setting(setting_keys::STORE_NOTIFY, true).await {
            return;
        }
        let store_name = |i: &ugl_store::StoreItem| match i.store {
            ugl_store::StoreId::Steam => "Steam",
            ugl_store::StoreId::Epic => "Epic Games Store",
        };
        let (title, body) = match new.as_slice() {
            [one] => (format!("Free on {}", store_name(one)), format!("{} is free to keep right now.", one.title)),
            many => (
                format!("{} games are free right now", many.len()),
                many.iter().map(|i| i.title.as_str()).collect::<Vec<_>>().join(", "),
            ),
        };
        if let Err(e) = app.notification().builder().title(title).body(body).show() {
            tracing::warn!("free game notification failed: {e}");
        }
    }

    /// Background refresh: checks every half hour, fetches when stale.
    pub fn start(self: &Arc<Self>, app: &AppHandle) {
        let (this, app) = (Arc::clone(self), app.clone());
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(STARTUP_DELAY).await;
            ugl_store::prune_images(&this.discover_dir, DISCOVER_IMAGE_AGE).await;
            loop {
                if this.library.setting(setting_keys::STORE_AUTO_REFRESH, true).await {
                    let epic = this.epic_enabled().await;
                    if this.fresh(epic).await.is_none() {
                        let feed = this.feed(&app, false).await;
                        if !feed.errors.is_empty() {
                            tracing::info!("store refresh: {:?}", feed.errors);
                        }
                    }
                }
                tokio::time::sleep(TICK).await;
            }
        });
    }
}

/// The user's region (Windows: Settings > Time & language > Region), so store
/// prices are in their currency. `None` lets the stores guess from the IP.
#[cfg(windows)]
fn region() -> Option<String> {
    use windows::Win32::Globalization::GetUserDefaultGeoName;
    let mut buf = [0u16; 16];
    // SAFETY: the buffer is valid for its length; the API writes at most that many u16s.
    let n = unsafe { GetUserDefaultGeoName(&mut buf) };
    let name = String::from_utf16_lossy(buf.get(..usize::try_from(n).ok()?.checked_sub(1)?)?);
    (name.len() == 2 && name.chars().all(|c| c.is_ascii_alphabetic())).then_some(name)
}

/// From the POSIX locale, e.g. `en_PH.UTF-8` -> "PH".
#[cfg(not(windows))]
fn region() -> Option<String> {
    let lang = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).ok()?;
    let cc = lang.split(['.', '@']).next()?.split('_').nth(1)?;
    (cc.len() == 2 && cc.chars().all(|c| c.is_ascii_alphabetic())).then(|| cc.to_ascii_uppercase())
}

/// Whether the platform's own launcher is installed (store pages open there,
/// where the user is signed in).
pub fn launcher_installed(app: &AppHandle, store: ugl_store::StoreId) -> bool {
    let platform = match store {
        ugl_store::StoreId::Steam => ugl_core::PlatformId::Steam,
        ugl_store::StoreId::Epic => ugl_core::PlatformId::Epic,
    };
    let state = app.state::<crate::AppState>();
    state.connectors.iter().any(|c| c.id() == platform && c.client_app().is_some())
}
