//! The unified library: runs connector scans and account syncs, reconciles
//! results into SQLite, and exposes view models plus game actions to the UI.
//!
//! Split by concern:
//! * `reconcile` – merging scan/sync results into `games`/`game_sources`
//! * `views`     – read models for the UI
//! * `actions`   – launch / install / uninstall / overrides
//! * `organize`  – favorites, hidden, manual games, merge/split, collections
//! * `accounts`  – linking, unlinking and owned-library sync
//! * `artwork`   – the artwork job queue (fetching lives in `ugl-artwork`)
//! * `settings`  – small key/value preferences
//! * `sessions`  – play sessions from the tracker, playtime reconciliation
//! * `stats`     – analytics for the dashboard
//! * `saves`     – save-backup preferences, backends and sync state
//! * `updates`   – online update checks and the versions they found

mod accounts;
mod actions;
mod artwork;
mod organize;
mod personal;
mod portable;
pub use personal::GameEdit;
mod reconcile;
mod saves;
mod sessions;
mod settings;
mod stats;
mod updates;
mod views;

#[cfg(test)]
mod tests;

pub use artwork::{ArtJob, ArtOutcome};
pub use organize::CollectionView;
pub use saves::{SaveBackendRow, SavePrefs, SaveSource, SaveTarget, SyncBase};
pub use sessions::{MIN_SESSION_SECS, PresenceInfo, SessionView, TrackTarget};
pub use settings::keys as setting_keys;
pub use stats::{DayTotal, GameTotal, PlatformTotal, Stats};
pub use views::{ArtImage, CustomArt, GameView, SourceView};

use crate::account::{AccountConnector, Tier};
use crate::connector::{Capabilities, PlatformConnector};
use crate::secrets::SecretStore;
use crate::util::unix_now;
use crate::{DiscoveredGame, Error, PlatformId, Result};
use rusqlite::Connection;
use serde::Serialize;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize)]
pub struct PlatformScan {
    pub platform: PlatformId,
    pub client_found: bool,
    pub installed: usize,
    pub error: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlatformInfo {
    pub platform: PlatformId,
    pub name: &'static str,
    pub capabilities: Capabilities,
    /// `None` when the platform has no account integration.
    pub account_tier: Option<Tier>,
}

pub struct Library {
    conn: Arc<Mutex<Connection>>,
    connectors: Vec<Arc<dyn PlatformConnector>>,
    account_connectors: Vec<Arc<dyn AccountConnector>>,
    secrets: Arc<dyn SecretStore>,
}

impl Library {
    pub fn new(
        conn: Connection,
        connectors: Vec<Arc<dyn PlatformConnector>>,
        account_connectors: Vec<Arc<dyn AccountConnector>>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self { conn: Arc::new(Mutex::new(conn)), connectors, account_connectors, secrets }
    }

    pub fn platforms(&self) -> Vec<PlatformInfo> {
        self.connectors
            .iter()
            .map(|c| PlatformInfo {
                platform: c.id(),
                name: c.id().display_name(),
                capabilities: c.capabilities(),
                account_tier: self.account_connector(c.id()).map(|a| a.tier()),
            })
            .collect()
    }

    fn account_connector(&self, platform: PlatformId) -> Option<&Arc<dyn AccountConnector>> {
        self.account_connectors.iter().find(|a| a.platform() == platform)
    }

    pub fn secrets(&self) -> Arc<dyn SecretStore> {
        Arc::clone(&self.secrets)
    }

    /// Run SQLite work on the blocking pool so the async runtime never stalls.
    pub(crate) async fn with_db<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().map_err(|_| Error::Task("database lock poisoned".into()))?;
            f(&mut guard)
        })
        .await
        .map_err(|e| Error::Task(e.to_string()))?
    }

    /// Run blocking keychain work off the async runtime.
    pub(crate) async fn with_secrets<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&dyn SecretStore) -> Result<T> + Send + 'static,
    {
        let store = Arc::clone(&self.secrets);
        tokio::task::spawn_blocking(move || f(store.as_ref())).await.map_err(|e| Error::Task(e.to_string()))?
    }

    /// Scan every connector in parallel, then reconcile all results in one transaction.
    pub async fn scan(&self) -> Result<Vec<PlatformScan>> {
        let handles: Vec<_> = self
            .connectors
            .iter()
            .map(|c| {
                let c = Arc::clone(c);
                (c.id(), tokio::task::spawn_blocking(move || c.discover_installed()))
            })
            .collect();

        let mut report = Vec::with_capacity(handles.len());
        let mut found: Vec<(PlatformId, Vec<DiscoveredGame>, Option<Vec<DiscoveredGame>>)> = Vec::new();
        for (platform, handle) in handles {
            let outcome = handle.await.map_err(|e| Error::Task(e.to_string())).and_then(|r| r);
            match outcome {
                Ok(discovery) => {
                    for w in &discovery.warnings {
                        tracing::warn!(%platform, "{w}");
                    }
                    report.push(PlatformScan {
                        platform,
                        client_found: discovery.client_found,
                        installed: discovery.games.len(),
                        error: None,
                        warnings: discovery.warnings,
                    });
                    found.push((platform, discovery.games, discovery.owned));
                }
                Err(e) => {
                    // A failed scan leaves that platform's rows untouched: we don't
                    // know what is installed, so we must not mark anything missing.
                    tracing::error!(%platform, "scan failed: {e}");
                    report.push(PlatformScan {
                        platform,
                        client_found: false,
                        installed: 0,
                        error: Some(e.to_string()),
                        warnings: Vec::new(),
                    });
                }
            }
        }

        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            let now = unix_now();
            for (platform, games, owned) in &found {
                reconcile::installed(&tx, *platform, games, now)?;
                if let Some(owned) = owned {
                    reconcile::owned(&tx, *platform, owned, now)?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await?;
        Ok(report)
    }
}
