use super::Library;
use super::reconcile::{Signal, insert_source};
use crate::util::{sort_title, unix_now};
use crate::{DiscoveredGame, Error, LaunchSpec, PlatformId, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
pub struct CollectionView {
    pub id: i64,
    pub name: String,
    pub count: i64,
}

impl Library {
    pub async fn set_favorite(&self, game_id: i64, value: bool) -> Result<()> {
        self.with_db(move |c| update_one(c, "UPDATE games SET favorite = ?1 WHERE id = ?2", value, game_id)).await
    }

    pub async fn set_hidden(&self, game_id: i64, value: bool) -> Result<()> {
        self.with_db(move |c| update_one(c, "UPDATE games SET hidden = ?1 WHERE id = ?2", value, game_id)).await
    }

    /// Add a non-store executable. Returns the new game id.
    pub async fn add_manual(&self, title: String, exe: String, args: Vec<String>) -> Result<i64> {
        self.with_db(move |conn| {
            let title = title.trim().to_string();
            if title.is_empty() {
                return Err(Error::parse("title", "must not be empty"));
            }
            let program = PathBuf::from(exe.trim());
            if !program.is_file() {
                return Err(Error::NotFound(format!("executable {}", program.display())));
            }
            let tx = conn.transaction()?;
            let now = unix_now();
            tx.execute(
                "INSERT INTO games (title, sort_title, dedup_key, created_at) VALUES (?1, ?2, NULL, ?3)",
                params![title, sort_title(&title), now],
            )?;
            let game_id = tx.last_insert_rowid();
            let uid:String=tx.query_row("SELECT 'manual:' || lower(hex(randomblob(16)))", [], |r|r.get(0))?;
            let mut game = DiscoveredGame::new(uid, &title, LaunchSpec::exec(&program, args));
            game.install_dir = program.parent().map(PathBuf::from);
            let source_id = insert_source(&tx, game_id, PlatformId::Manual, &game, now, Signal::Installed)?;
            // Manual games can still get artwork from SteamGridDB by title.
            tx.execute(
                "INSERT INTO artwork (source_id, kind, origins_json, status, updated_at)
                 SELECT ?1, k.kind, ?2, 'pending', ?3 FROM (SELECT 'cover' AS kind UNION SELECT 'hero' UNION SELECT 'logo') k",
                params![
                    source_id,
                    serde_json::to_string(&[crate::ArtRef::SteamGridDb { title: title.clone(), steam_appid: None }])?,
                    now
                ],
            )?;
            tx.commit()?;
            Ok(game_id)
        })
        .await
    }

    /// Remove a manually added game. Store games come back on the next scan, so they can only be hidden.
    pub async fn remove_manual(&self, game_id: i64) -> Result<()> {
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            let non_manual: i64 = tx.query_row(
                "SELECT COUNT(*) FROM game_sources WHERE game_id = ?1 AND platform != 'manual'",
                [game_id],
                |r| r.get(0),
            )?;
            if non_manual > 0 {
                return Err(Error::Unsupported("store games can be hidden, not removed".into()));
            }
            tx.execute("DELETE FROM games WHERE id = ?1", [game_id])?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Merge `from` into `into`: all sources, favorites and collection
    /// memberships move over and `from` is deleted.
    pub async fn merge_games(&self, into: i64, from: i64) -> Result<()> {
        if into == from {
            return Err(Error::parse("merge", "cannot merge a game with itself"));
        }
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            for id in [into, from] {
                let exists: Option<i64> =
                    tx.query_row("SELECT id FROM games WHERE id = ?1", [id], |r| r.get(0)).optional()?;
                exists.ok_or_else(|| Error::NotFound(format!("game {id}")))?;
            }
            tx.execute("UPDATE game_sources SET game_id = ?1 WHERE game_id = ?2", params![into, from])?;
            tx.execute(
                "UPDATE games SET favorite = MAX(favorite, (SELECT favorite FROM games WHERE id = ?2)),
                 preferred_source = COALESCE(preferred_source, (SELECT preferred_source FROM games WHERE id = ?2)),
                 local_coop = MAX(local_coop, (SELECT local_coop FROM games WHERE id = ?2)),
                 queue_position = COALESCE(queue_position, (SELECT queue_position FROM games WHERE id = ?2)),
                 finished_at = CASE WHEN progress = '' THEN (SELECT finished_at FROM games WHERE id = ?2) ELSE finished_at END,
                 progress = CASE WHEN progress = '' THEN (SELECT progress FROM games WHERE id = ?2) ELSE progress END WHERE id = ?1",
                params![into, from],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO collection_games (collection_id, game_id)
                 SELECT collection_id, ?1 FROM collection_games WHERE game_id = ?2",
                params![into, from],
            )?;
            // Custom art moves over where the kept entry has none of its own.
            tx.execute("UPDATE OR IGNORE custom_art SET game_id = ?1 WHERE game_id = ?2", params![into, from])?;
            tx.execute("DELETE FROM games WHERE id = ?1", [from])?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Move one source out into its own game. The new game is never
    /// auto-grouped again, so a later scan won't undo the split.
    pub async fn split_source(&self, source_id: i64) -> Result<i64> {
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            let (game_id, title): (i64, String) = tx
                .query_row("SELECT game_id, title FROM game_sources WHERE id = ?1", [source_id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?
                .ok_or_else(|| Error::NotFound(format!("source {source_id}")))?;
            let siblings: i64 =
                tx.query_row("SELECT COUNT(*) FROM game_sources WHERE game_id = ?1", [game_id], |r| r.get(0))?;
            if siblings < 2 {
                return Err(Error::Unsupported("this game has only one source".into()));
            }
            tx.execute(
                "INSERT INTO games (title, sort_title, dedup_key, favorite, hidden, created_at)
                 SELECT ?1, ?2, NULL, favorite, hidden, ?3 FROM games WHERE id = ?4",
                params![title, sort_title(&title), unix_now(), game_id],
            )?;
            let new_id = tx.last_insert_rowid();
            tx.execute("UPDATE game_sources SET game_id = ?1 WHERE id = ?2", params![new_id, source_id])?;
            // The remaining game must not re-absorb future same-title sources either.
            tx.execute(
                "UPDATE games SET dedup_key = NULL, preferred_source = NULLIF(preferred_source, ?2) WHERE id = ?1",
                params![game_id, source_id],
            )?;
            tx.commit()?;
            Ok(new_id)
        })
        .await
    }

    pub async fn collections(&self) -> Result<Vec<CollectionView>> {
        self.with_db(|conn| {
            let mut stmt = conn.prepare(
                "SELECT c.id, c.name, COUNT(cg.game_id) FROM collections c
                 LEFT JOIN collection_games cg ON cg.collection_id = c.id
                 GROUP BY c.id ORDER BY c.name COLLATE NOCASE",
            )?;
            let rows =
                stmt.query_map([], |r| Ok(CollectionView { id: r.get(0)?, name: r.get(1)?, count: r.get(2)? }))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }

    pub async fn create_collection(&self, name: String) -> Result<i64> {
        self.with_db(move |conn| {
            let name = valid_name(&name)?;
            conn.execute("INSERT INTO collections (name, created_at) VALUES (?1, ?2)", params![name, unix_now()])
                .map_err(|e| duplicate_or(e, &name))?;
            Ok(conn.last_insert_rowid())
        })
        .await
    }

    pub async fn rename_collection(&self, id: i64, name: String) -> Result<()> {
        self.with_db(move |conn| {
            let name = valid_name(&name)?;
            let n = conn
                .execute("UPDATE collections SET name = ?1 WHERE id = ?2", params![name, id])
                .map_err(|e| duplicate_or(e, &name))?;
            if n == 0 { Err(Error::NotFound(format!("collection {id}"))) } else { Ok(()) }
        })
        .await
    }

    pub async fn delete_collection(&self, id: i64) -> Result<()> {
        self.with_db(move |conn| {
            conn.execute("DELETE FROM collections WHERE id = ?1", [id])?;
            Ok(())
        })
        .await
    }

    pub async fn set_in_collection(&self, collection_id: i64, game_id: i64, member: bool) -> Result<()> {
        self.with_db(move |conn| {
            if member {
                conn.execute(
                    "INSERT OR IGNORE INTO collection_games (collection_id, game_id) VALUES (?1, ?2)",
                    params![collection_id, game_id],
                )?;
            } else {
                conn.execute(
                    "DELETE FROM collection_games WHERE collection_id = ?1 AND game_id = ?2",
                    params![collection_id, game_id],
                )?;
            }
            Ok(())
        })
        .await
    }
}

fn valid_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(Error::parse("collection name", "must be 1–60 characters"));
    }
    Ok(name.to_string())
}

fn duplicate_or(e: rusqlite::Error, name: &str) -> Error {
    match e {
        rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => {
            Error::parse("collection name", format!("a collection named “{name}” already exists"))
        }
        other => other.into(),
    }
}

fn update_one(conn: &Connection, sql: &str, value: bool, id: i64) -> Result<()> {
    match conn.execute(sql, params![value, id])? {
        0 => Err(Error::NotFound(format!("game {id}"))),
        _ => Ok(()),
    }
}
