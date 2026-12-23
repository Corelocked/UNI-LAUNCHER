//! Online update checks for launchers that record an update only once they
//! have asked their server themselves (HoYoPlay). Scans store each installed
//! copy's [`UpdateCheck`]; this worker reads the launchers' public, sign-in
//! free version lists and stores the newest version per copy, which the
//! library compares with the installed one.
//!
//! Checks run after scans at most every [`MIN_GAP`] (scans happen on every
//! install-folder change), immediately on the Rescan button, and never
//! overlap. A failed request keeps the last known result.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use ugl_core::{UpdateCheck, UpdateFeed};

use crate::{AppState, tray};

/// Emitted when newly found versions changed what the library shows.
pub const EVENT_UPDATES_CHECKED: &str = "library://updates-checked";
/// Automatic checks are at most this frequent.
const MIN_GAP: Duration = Duration::from_secs(30 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct GameUpdates {
    running: AtomicBool,
    last: std::sync::Mutex<Option<Instant>>,
}

impl GameUpdates {
    /// Check in the background, unless a check is running or (when not
    /// `force`d) one finished recently.
    pub fn kick(self: &Arc<Self>, app: &AppHandle, force: bool) {
        let recent = self.last.lock().expect("update check clock").is_some_and(|t| t.elapsed() < MIN_GAP);
        if (recent && !force) || self.running.swap(true, Ordering::AcqRel) {
            return;
        }
        let (this, app) = (Arc::clone(self), app.clone());
        tauri::async_runtime::spawn(async move {
            if let Err(e) = check(&app).await {
                tracing::warn!("game update check failed: {e}");
            }
            *this.last.lock().expect("update check clock") = Some(Instant::now());
            this.running.store(false, Ordering::Release);
        });
    }
}

async fn check(app: &AppHandle) -> ugl_core::Result<()> {
    let state = app.state::<AppState>();
    let checks = state.library.update_checks().await?;
    if checks.is_empty() {
        return Ok(());
    }
    // Each feed lists all of a launcher's games, so it is fetched once.
    let urls: HashSet<&str> = checks.iter().map(|(_, c)| feed_url(c)).collect();
    let mut versions: HashMap<&str, HashMap<String, String>> = HashMap::new();
    for url in urls {
        match fetch(&state.http, url).await {
            Ok(body) => {
                versions.insert(url, ugl_hoyoplay::latest_versions(&body));
            }
            Err(e) => tracing::info!("update feed {url} unavailable: {e}"),
        }
    }
    let found: Vec<(i64, String)> = checks
        .iter()
        .filter_map(|(id, c)| {
            let UpdateFeed::Hoyoplay { url, biz } = &c.feed;
            Some((*id, versions.get(url.as_str())?.get(biz)?.clone()))
        })
        .collect();
    tracing::info!("update check: {} of {} installed copies matched", found.len(), checks.len());
    if state.library.set_latest_versions(found).await? {
        let _ = app.emit(EVENT_UPDATES_CHECKED, ());
        tray::refresh(app);
    }
    Ok(())
}

fn feed_url(check: &UpdateCheck) -> &str {
    match &check.feed {
        UpdateFeed::Hoyoplay { url, .. } => url,
    }
}

async fn fetch(http: &reqwest::Client, url: &str) -> Result<String, String> {
    let resp = http.get(url).timeout(REQUEST_TIMEOUT).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    resp.text().await.map_err(|e| e.to_string())
}
