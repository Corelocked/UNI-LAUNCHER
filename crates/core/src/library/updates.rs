//! Online update checks: scans record where each installed copy's launcher
//! publishes its current version (`update_check_json`); the app's update
//! worker fetches those feeds and stores what it found (`latest_version`).
//! Views compare the two, so a newer version shows as "update available" even
//! though the launcher wrote nothing locally yet.

use super::Library;
use crate::{Result, UpdateCheck};
use rusqlite::params;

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
