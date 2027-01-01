//! Keeps the library current without the user pressing Rescan:
//!
//! * install folders are watched, so installs/uninstalls/updates rescan in seconds;
//! * linked accounts are re-synced every so often and when the window comes
//!   back into focus after a while (new purchases and claimed free games);
//! * opening a store page schedules follow-up syncs for the claim/purchase;
//! * scans are followed by online update checks for launchers that need them
//!   (see `game_updates`).
//!
//! Everything goes through one lock, so scans never overlap.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Mutex, mpsc};
use ugl_core::library::{PlatformScan, setting_keys};
use ugl_core::util::unix_now;
use ugl_core::{PlatformConnector, WatchDir};

use crate::commands::EVENT_ACCOUNTS_SYNCED;
use crate::game_updates::{EVENT_UPDATES_CHECKED, GameUpdates};
use crate::{AppState, EVENT_SCAN_FINISHED, tray};

/// Account sync cadence while the app runs.
const SYNC_EVERY: Duration = Duration::from_secs(45 * 60);
/// Coming back to the window re-syncs if the last sync is older than this.
const FOCUS_STALE_SECS: i64 = 10 * 60;
/// File events settle for this long before a rescan (Steam writes manifests in bursts).
const SETTLE: Duration = Duration::from_secs(4);
/// A running download keeps writing manifests: don't wait for quiet forever.
const MAX_SETTLE: Duration = Duration::from_secs(12);
/// How often running launcher downloads are read for the progress display.
const PROGRESS_EVERY: Duration = Duration::from_secs(3);
/// At most one watcher-triggered scan per this interval (downloads touch manifests constantly).
const MIN_SCAN_GAP: Duration = Duration::from_secs(20);
/// Follow-up account syncs after a store page was opened.
const FOLLOW_UPS: [Duration; 2] = [Duration::from_secs(3 * 60), Duration::from_secs(10 * 60)];

pub struct LibrarySync {
    lock: Mutex<()>,
    last_account_sync: AtomicI64,
    watcher: std::sync::Mutex<Option<notify::RecommendedWatcher>>,
    watched: std::sync::Mutex<Vec<WatchDir>>,
    events: mpsc::UnboundedSender<()>,
    events_rx: std::sync::Mutex<Option<mpsc::UnboundedReceiver<()>>>,
    follow_up_gen: AtomicU64,
    updates: Arc<GameUpdates>,
}

impl LibrarySync {
    pub fn new() -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            lock: Mutex::new(()),
            last_account_sync: AtomicI64::new(0),
            watcher: std::sync::Mutex::new(None),
            watched: std::sync::Mutex::new(Vec::new()),
            events: tx,
            events_rx: std::sync::Mutex::new(Some(rx)),
            follow_up_gen: AtomicU64::new(0),
            updates: Arc::default(),
        })
    }

    async fn enabled(app: &AppHandle) -> bool {
        app.state::<AppState>().library.setting(setting_keys::LIBRARY_AUTO_SYNC, true).await
    }

    /// Local scan + account sync + artwork (startup and the Rescan button).
    pub async fn refresh_all(&self, app: &AppHandle) -> ugl_core::Result<Vec<PlatformScan>> {
        let _guard = self.lock.lock().await;
        let report = self.scan_locked(app, true).await?;
        self.sync_locked(app).await?;
        Ok(report)
    }

    pub async fn retry_account(&self, app: &AppHandle, id: i64) -> ugl_core::Result<()> {
        let _guard = self.lock.lock().await;
        let state = app.state::<AppState>();
        let report = state.library.sync_account(id).await?;
        state.artwork.kick(app);
        tray::refresh(app);
        let _ = app.emit(EVENT_ACCOUNTS_SYNCED, [report]);
        Ok(())
    }

    pub async fn scan_local(&self, app: &AppHandle) -> ugl_core::Result<()> {
        let _guard = self.lock.lock().await;
        self.scan_locked(app, false).await?;
        Ok(())
    }

    /// `check_updates_now` skips the online update check's rate limit (the
    /// Rescan button); otherwise it runs only if the last one is old.
    async fn scan_locked(&self, app: &AppHandle, check_updates_now: bool) -> ugl_core::Result<Vec<PlatformScan>> {
        let state = app.state::<AppState>();
        let report = state.library.scan().await?;
        let _ = app.emit(EVENT_SCAN_FINISHED, &report);
        state.activity.retarget().await;
        state.artwork.kick(app);
        self.updates.kick(app, check_updates_now);
        tray::refresh(app);
        self.rewatch(app).await;
        Ok(report)
    }

    async fn sync_locked(&self, app: &AppHandle) -> ugl_core::Result<()> {
        let state = app.state::<AppState>();
        let synced = state.library.sync_accounts().await?;
        self.last_account_sync.store(unix_now(), Ordering::Release);
        if !synced.is_empty() {
            let _ = app.emit(EVENT_ACCOUNTS_SYNCED, &synced);
            state.artwork.kick(app);
            tray::refresh(app);
        }
        Ok(())
    }

    /// Background account sync (plus a cheap local scan for launchers that
    /// can't be watched, such as Xbox).
    async fn background_refresh(&self, app: &AppHandle) {
        let _guard = self.lock.lock().await;
        if let Err(e) = self.scan_locked(app, false).await {
            tracing::warn!("background scan failed: {e}");
        }
        if let Err(e) = self.sync_locked(app).await {
            tracing::warn!("background account sync failed: {e}");
        }
    }

    /// Watch the connectors' install folders again (libraries can be added).
    async fn rewatch(&self, app: &AppHandle) {
        let connectors: Vec<Arc<dyn PlatformConnector>> = app.state::<AppState>().connectors.clone();
        let dirs = tokio::task::spawn_blocking(move || {
            let mut all: Vec<WatchDir> = connectors.iter().flat_map(|c| c.watch_dirs()).collect();
            all.sort_by(|a, b| a.dir.cmp(&b.dir));
            all.dedup_by(|a, b| a.dir == b.dir);
            all
        })
        .await
        .unwrap_or_default();
        {
            let watched = self.watched.lock().expect("watch list lock");
            if *watched == dirs && self.watcher.lock().expect("watcher lock").is_some() {
                return;
            }
        }
        use notify::{RecursiveMode, Watcher};
        let filter = dirs.clone();
        let tx = self.events.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            if matches!(event.kind, notify::EventKind::Access(_)) {
                return;
            }
            if event.paths.iter().any(|p| filter.iter().any(|w| w.matches(p))) {
                let _ = tx.send(());
            }
        });
        let mut watcher = match watcher {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("install folder watcher unavailable: {e}");
                return;
            }
        };
        let mut ok = BTreeSet::new();
        for w in &dirs {
            match watcher.watch(&w.dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    ok.insert(w.dir.display().to_string());
                }
                Err(e) => tracing::debug!("cannot watch {}: {e}", w.dir.display()),
            }
        }
        tracing::info!("watching {} install folder(s)", ok.len());
        *self.watcher.lock().expect("watcher lock") = Some(watcher);
        *self.watched.lock().expect("watch list lock") = dirs;
    }

    /// Start the watcher loop and the periodic sync.
    pub fn start(self: &Arc<Self>, app: &AppHandle) {
        let rx = self.events_rx.lock().expect("events lock").take();
        if let Some(mut rx) = rx {
            let (this, app) = (Arc::clone(self), app.clone());
            tauri::async_runtime::spawn(async move {
                let mut last_scan = tokio::time::Instant::now() - MIN_SCAN_GAP;
                while rx.recv().await.is_some() {
                    // Settle: keep waiting while events keep coming.
                    let first = tokio::time::Instant::now();
                    loop {
                        tokio::time::sleep(SETTLE).await;
                        let mut more = false;
                        while rx.try_recv().is_ok() {
                            more = true;
                        }
                        if !more || first.elapsed() >= MAX_SETTLE {
                            break;
                        }
                    }
                    let wait = MIN_SCAN_GAP.saturating_sub(last_scan.elapsed());
                    tokio::time::sleep(wait).await;
                    while rx.try_recv().is_ok() {}
                    if !Self::enabled(&app).await {
                        continue;
                    }
                    last_scan = tokio::time::Instant::now();
                    let _guard = this.lock.lock().await;
                    if let Err(e) = this.scan_locked(&app, false).await {
                        tracing::warn!("rescan after install change failed: {e}");
                    }
                }
            });
        }

        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(PROGRESS_EVERY).await;
                match poll_downloads(&handle).await {
                    Ok(true) => {
                        let _ = handle.emit(EVENT_UPDATES_CHECKED, ());
                    }
                    Ok(false) => {}
                    Err(e) => tracing::debug!("reading download progress failed: {e}"),
                }
            }
        });

        let (this, app) = (Arc::clone(self), app.clone());
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(SYNC_EVERY).await;
                if Self::enabled(&app).await {
                    this.background_refresh(&app).await;
                }
            }
        });
    }

    /// The window regained focus: re-sync accounts if it has been a while.
    pub fn on_focus(self: &Arc<Self>, app: &AppHandle) {
        let age = unix_now() - self.last_account_sync.load(Ordering::Acquire);
        if age < FOCUS_STALE_SECS || self.lock.try_lock().is_err() {
            return;
        }
        // Claim the slot now so rapid focus changes don't queue several syncs.
        self.last_account_sync.store(unix_now(), Ordering::Release);
        let (this, app) = (Arc::clone(self), app.clone());
        tauri::async_runtime::spawn(async move {
            if Self::enabled(&app).await {
                this.background_refresh(&app).await;
            }
        });
    }

    /// A store page was opened (maybe to buy or claim): sync a few minutes
    /// later, and once more after that. Newer requests replace older ones.
    pub fn follow_up(self: &Arc<Self>, app: &AppHandle) {
        let generation = self.follow_up_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let (this, app) = (Arc::clone(self), app.clone());
        tauri::async_runtime::spawn(async move {
            let mut elapsed = Duration::ZERO;
            for at in FOLLOW_UPS {
                tokio::time::sleep(at - elapsed).await;
                elapsed = at;
                if this.follow_up_gen.load(Ordering::Acquire) != generation {
                    return;
                }
                if Self::enabled(&app).await {
                    this.background_refresh(&app).await;
                }
            }
        });
    }
}

/// Re-read the state of updates that launchers are downloading right now.
/// Returns whether anything changed; costs one query when nothing downloads.
async fn poll_downloads(app: &AppHandle) -> ugl_core::Result<bool> {
    let state = app.state::<AppState>();
    let mut changed = false;
    for (source_id, platform, game_id, dir) in state.library.downloading().await? {
        let Some(connector) = state.connectors.iter().find(|c| c.id() == platform).cloned() else { continue };
        let read = tokio::task::spawn_blocking(move || connector.update_progress(&game_id, &dir)).await;
        // Launchers without live progress keep what the last scan found.
        if let Ok(Ok(update)) = read {
            changed |= state.library.set_update_state(source_id, update).await?;
        }
    }
    Ok(changed)
}
