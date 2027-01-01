//! Online update checks: scans record where each installed copy's launcher
//! publishes its current version (`update_check_json`); the app's update
//! worker fetches those feeds and stores what it found (`latest_version`).
//! Views compare the two, so a newer version shows as "update available" even
//! though the launcher wrote nothing locally yet.

use super::Library;
use crate::Error;
use crate::{PlatformId, Result, UpdateCheck, UpdateState, UpdateStatus};
use rusqlite::{OptionalExtension, params};
use std::path::PathBuf;

impl Library {
    /// Installed copies whose updates can be checked online, as `(source id, check)`.
    pub async fn update_checks(&self) -> Result<Vec<(i64, UpdateCheck)>> {
        self.with_db(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, update_check_json FROM game_sources WHERE installed = 1 AND update_check_json IS NOT NULL",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            // A check written by another app version may not parse; skip it.
            Ok(rows.into_iter().filter_map(|(id, json)| Some((id, serde_json::from_str(&json).ok()?))).collect())
        })
        .await
    }

    /// Installed copies whose launcher is downloading an update right now:
    /// `(source id, platform, platform game id, install folder)`.
    pub async fn downloading(&self) -> Result<Vec<(i64, PlatformId, String, PathBuf)>> {
        self.with_db(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, platform, platform_game_id, install_dir, update_json FROM game_sources
                 WHERE installed = 1 AND update_json IS NOT NULL AND install_dir IS NOT NULL",
            )?;
            let mut rows = stmt.query([])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                let state: Option<UpdateState> = serde_json::from_str(&r.get::<_, String>(4)?).ok();
                if state.is_some_and(|s| s.status == UpdateStatus::Downloading) {
                    let dir: String = r.get(3)?;
                    out.push((r.get(0)?, r.get::<_, String>(1)?.parse()?, r.get(2)?, PathBuf::from(dir)));
                }
            }
            Ok(out)
        })
        .await
    }

    /// Record a polled update state. Returns whether it changed.
    pub async fn set_update_state(&self, source_id: i64, state: Option<UpdateState>) -> Result<bool> {
        self.with_db(move |conn| {
            let json = state.as_ref().map(serde_json::to_string).transpose()?;
            let n = conn.execute(
                "UPDATE game_sources SET update_json = ?1
                 WHERE id = ?2 AND installed = 1 AND update_json IS NOT ?1",
                params![json, source_id],
            )?;
            Ok(n > 0)
        })
        .await
    }

    /// The online update check and install folder of one installed copy.
    pub async fn update_target(&self, source_id: i64) -> Result<(UpdateCheck, PathBuf, String)> {
        self.with_db(move |conn| {
            let row: Option<(Option<String>, Option<String>, String)> = conn
                .query_row(
                    "SELECT update_check_json, install_dir, title FROM game_sources WHERE id = ?1 AND installed = 1",
                    [source_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((Some(check), Some(dir), title)) = row else {
                return Err(Error::NotFound(format!("update information for source {source_id}")));
            };
            Ok((serde_json::from_str(&check)?, PathBuf::from(dir), title))
        })
        .await
    }

    /// Store the newest versions found online. Returns whether anything
    /// changed, so the UI is only refreshed when it matters.
    pub async fn set_latest_versions(&self, found: Vec<(i64, String)>) -> Result<bool> {
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            let mut changed = 0;
            for (id, version) in &found {
                changed += tx.execute(
                    "UPDATE game_sources SET latest_version = ?1 WHERE id = ?2 AND latest_version IS NOT ?1",
                    params![version, id],
                )?;
            }
            tx.commit()?;
            Ok(changed > 0)
        })
        .await
    }
}
