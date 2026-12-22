//! Persistence for save-game backup: per-game preferences, configured storage
//! backends (secrets stay in the keychain) and the last synced save state.

use super::Library;
use crate::util::unix_now;
use crate::{Error, PlatformId, Result};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct SaveSource {
    pub source_id: i64,
    pub platform: PlatformId,
    pub platform_game_id: String,
    pub title: String,
    pub installed: bool,
    pub install_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavePrefs {
    /// Back up after playing and check for newer backups before launching.
    pub auto_sync: bool,
    /// Extra files or folders the user added.
    pub custom_paths: Vec<String>,
    /// Manifest entry chosen by hand when automatic matching fails.
    pub manifest_name: Option<String>,
}

impl Default for SavePrefs {
    fn default() -> Self {
        Self { auto_sync: true, custom_paths: Vec::new(), manifest_name: None }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SaveTarget {
    pub game_id: i64,
    pub title: String,
    pub sources: Vec<SaveSource>,
    pub prefs: SavePrefs,
}

/// The save state this PC last had in common with the backups.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncBase {
    pub snapshot_id: String,
    pub tree_hash: String,
    pub synced_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SaveBackendRow {
    pub id: i64,
    pub name: String,
    pub config_json: String,
    pub secret_ref: Option<String>,
    pub key_ref: Option<String>,
    pub encrypted: bool,
    pub enabled: bool,
    pub created_at: i64,
    pub last_ok: Option<i64>,
    pub last_error: Option<String>,
}

const BACKEND_COLS: &str =
    "id, name, config_json, secret_ref, key_ref, encrypted, enabled, created_at, last_ok, last_error";

fn backend_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SaveBackendRow> {
    Ok(SaveBackendRow {
        id: r.get(0)?,
        name: r.get(1)?,
        config_json: r.get(2)?,
        secret_ref: r.get(3)?,
        key_ref: r.get(4)?,
        encrypted: r.get(5)?,
        enabled: r.get(6)?,
        created_at: r.get(7)?,
        last_ok: r.get(8)?,
        last_error: r.get(9)?,
    })
}

impl Library {
    /// Everything needed to locate a game's saves.
    pub async fn save_target(&self, game_id: i64) -> Result<Option<SaveTarget>> {
        self.with_db(move |conn| {
            let Some(title): Option<String> =
                conn.query_row("SELECT title FROM games WHERE id = ?1", [game_id], |r| r.get(0)).optional()?
            else {
                return Ok(None);
            };
            let mut stmt = conn.prepare(
                "SELECT id, platform, platform_game_id, title, installed OR exe_override IS NOT NULL, install_dir
                 FROM game_sources WHERE game_id = ?1 ORDER BY installed DESC,
                 (id IS (SELECT preferred_source FROM games WHERE id = ?1)) DESC, id",
            )?;
            let mut sources = Vec::new();
            let mut rows = stmt.query([game_id])?;
            while let Some(r) = rows.next()? {
                sources.push(SaveSource {
                    source_id: r.get(0)?,
                    platform: r.get::<_, String>(1)?.parse()?,
                    platform_game_id: r.get(2)?,
                    title: r.get(3)?,
                    installed: r.get(4)?,
                    install_dir: r.get(5)?,
                });
            }
            let prefs = conn
                .query_row(
                    "SELECT auto_sync, custom_paths_json, manifest_name FROM save_prefs WHERE game_id = ?1",
                    [game_id],
                    |r| Ok((r.get::<_, bool>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)),
                )
                .optional()?
                .map(|(auto_sync, paths, manifest_name)| -> Result<SavePrefs> {
                    let custom_paths = paths.map(|p| serde_json::from_str(&p)).transpose()?.unwrap_or_default();
                    Ok(SavePrefs { auto_sync, custom_paths, manifest_name })
                })
                .transpose()?
                .unwrap_or_default();
            Ok(Some(SaveTarget { game_id, title, sources, prefs }))
        })
        .await
    }

    pub async fn save_prefs_set(&self, game_id: i64, prefs: SavePrefs) -> Result<()> {
        if prefs.custom_paths.len() > 32 || prefs.custom_paths.iter().any(|p| p.len() > 1024) {
            return Err(Error::parse("save locations", "too many or too long"));
        }
        let paths = (!prefs.custom_paths.is_empty()).then(|| serde_json::to_string(&prefs.custom_paths)).transpose()?;
        self.with_db(move |conn| {
            conn.execute(
                "INSERT INTO save_prefs (game_id, auto_sync, custom_paths_json, manifest_name) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(game_id) DO UPDATE SET auto_sync = excluded.auto_sync,
                    custom_paths_json = excluded.custom_paths_json, manifest_name = excluded.manifest_name",
                params![game_id, prefs.auto_sync, paths, prefs.manifest_name],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn save_base(&self, game_id: i64) -> Result<Option<SyncBase>> {
        self.with_db(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT snapshot_id, tree_hash, synced_at FROM save_state WHERE game_id = ?1",
                    [game_id],
                    |r| Ok(SyncBase { snapshot_id: r.get(0)?, tree_hash: r.get(1)?, synced_at: r.get(2)? }),
                )
                .optional()?)
        })
        .await
    }

    pub async fn save_base_set(&self, game_id: i64, snapshot_id: String, tree_hash: String) -> Result<()> {
        self.with_db(move |conn| {
            conn.execute(
                "INSERT INTO save_state (game_id, snapshot_id, tree_hash, synced_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(game_id) DO UPDATE SET snapshot_id = excluded.snapshot_id,
                    tree_hash = excluded.tree_hash, synced_at = excluded.synced_at",
                params![game_id, snapshot_id, tree_hash, unix_now()],
            )?;
            Ok(())
        })
        .await
    }

    /// The game a source belongs to.
    pub async fn source_game_id(&self, source_id: i64) -> Result<Option<i64>> {
        self.with_db(move |conn| {
            Ok(conn
                .query_row("SELECT game_id FROM game_sources WHERE id = ?1", [source_id], |r| r.get(0))
                .optional()?)
        })
        .await
    }

    pub async fn save_backends(&self) -> Result<Vec<SaveBackendRow>> {
        self.with_db(|conn| {
            let mut stmt = conn.prepare(&format!("SELECT {BACKEND_COLS} FROM save_backends ORDER BY id"))?;
            let rows = stmt.query_map([], backend_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    pub async fn save_backend(&self, id: i64) -> Result<Option<SaveBackendRow>> {
        self.with_db(move |conn| {
            Ok(conn
                .query_row(&format!("SELECT {BACKEND_COLS} FROM save_backends WHERE id = ?1"), [id], backend_row)
                .optional()?)
        })
        .await
    }

    pub async fn save_backend_insert(
        &self,
        name: String,
        config_json: String,
        secret_ref: Option<String>,
        key_ref: Option<String>,
        encrypted: bool,
    ) -> Result<i64> {
        self.with_db(move |conn| {
            conn.execute(
                "INSERT INTO save_backends (name, config_json, secret_ref, key_ref, encrypted, created_at, last_ok)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![name, config_json, secret_ref, key_ref, encrypted, unix_now()],
            )?;
            Ok(conn.last_insert_rowid())
        })
        .await
    }

    /// Remove a backend; returns the row so its keychain entries can be deleted.
    pub async fn save_backend_delete(&self, id: i64) -> Result<Option<SaveBackendRow>> {
        self.with_db(move |conn| {
            let row = conn
                .query_row(&format!("SELECT {BACKEND_COLS} FROM save_backends WHERE id = ?1"), [id], backend_row)
                .optional()?;
            conn.execute("DELETE FROM save_backends WHERE id = ?1", [id])?;
            Ok(row)
        })
        .await
    }

    pub async fn save_backend_set_enabled(&self, id: i64, enabled: bool) -> Result<()> {
        self.with_db(move |conn| {
            conn.execute("UPDATE save_backends SET enabled = ?2 WHERE id = ?1", params![id, enabled])?;
            Ok(())
        })
        .await
    }

    pub async fn save_backend_rename(&self, id: i64, name: String) -> Result<()> {
        self.with_db(move |conn| {
            conn.execute("UPDATE save_backends SET name = ?2 WHERE id = ?1", params![id, name])?;
            Ok(())
        })
        .await
    }

    /// Record the outcome of the last operation on a backend.
    pub async fn save_backend_report(&self, id: i64, error: Option<String>) -> Result<()> {
        self.with_db(move |conn| {
            match error {
                None => conn.execute(
                    "UPDATE save_backends SET last_ok = ?2, last_error = NULL WHERE id = ?1",
                    params![id, unix_now()],
                )?,
                Some(e) => conn.execute("UPDATE save_backends SET last_error = ?2 WHERE id = ?1", params![id, e])?,
            };
            Ok(())
        })
        .await
    }
}
