//! Store page backend: keeps the Steam/Epic feed cached on disk, refreshes it
//! in the background and announces newly free games.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::Mutex;
use ugl_core::library::{Library, setting_keys};
use ugl_core::util::unix_now;
use ugl_store::{StoreClient, StoreFeed};

pub const EVENT_STORE_UPDATED: &str = "store://updated";

/// A feed older than this is refetched when the page opens or in the background.
const STALE_SECS: i64 = 4 * 3600;
/// How often the background loop checks for staleness.
const TICK: Duration = Duration::from_secs(30 * 60);
/// Delay before the first background check, so startup stays quiet.
const STARTUP_DELAY: Duration = Duration::from_secs(45);

pub struct StoreService {
    library: Arc<Library>,
    client: StoreClient,
    feed_path: PathBuf,
    image_dir: PathBuf,
    feed: Mutex<Option<StoreFeed>>,
    /// Held during a fetch so concurrent requests share one.
    fetching: Mutex<()>,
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
        })
    }

    pub fn image_dir(&self) -> &std::path::Path {
        &self.image_dir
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
        // Someone else refreshed while we waited for the lock.
        if let Some(f) = self.feed.lock().await.clone()
            && Some(f.fetched_at) != before
            && f.epic_included == epic
        {
            return f;
        }
        let country = self.country().await;
        let mut feed = self.client.fetch(epic, country.as_deref(), unix_now()).await;
        let nothing = feed.free.is_empty() && feed.steam.iter().all(|s| s.items.is_empty());
        if nothing && !feed.errors.is_empty() {
            // Offline: keep showing what we had, with the error.
            if let Some(mut old) = self.feed.lock().await.clone() {
                old.errors = feed.errors;
                return old;
            }
        }
        ugl_store::cache_images(self.client.http(), &mut feed, &self.image_dir).await;
        if let Err(e) = ugl_store::save_feed(&self.feed_path, &feed) {
            tracing::warn!("could not save store feed: {e}");
        }
        *self.feed.lock().await = Some(feed.clone());
        self.announce_new_free(app, &feed).await;
        let _ = app.emit(EVENT_STORE_UPDATED, ());
        feed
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
        let free_now: Vec<_> = feed.free.iter().filter(|i| i.free_from.is_none_or(|f| f <= now)).collect();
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
