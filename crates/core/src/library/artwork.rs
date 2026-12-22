//! Artwork job queue. The fetch/resize/encode worker lives in `ugl-artwork`;
//! this side only hands out jobs and records outcomes.

use super::Library;
use crate::util::unix_now;
use crate::{ArtKind, ArtRef, Result};
use rusqlite::{OptionalExtension, params};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct ArtJob {
    pub source_id: i64,
    pub kind: ArtKind,
    pub origins: Vec<ArtRef>,
    pub attempts: i64,
}

#[derive(Debug, Clone)]
pub enum ArtOutcome {
    /// Cached at `path`; `remote_url` is the public https origin, when it came
    /// from the web (Discord presence can show it).
    Stored { path: PathBuf, remote_url: Option<String> },
    /// Every origin was tried and none has this image. Not retried until origins change.
    Missing,
    /// Transient failure (network, decode); retried with backoff.
    Failed(String),
}

const MAX_ATTEMPTS: i64 = 4;

fn unix_millis() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Library {
    /// Next jobs to work on: pending rows, plus failed rows whose backoff
    /// (10 min × attempts) has elapsed.
    pub async fn art_jobs(&self, limit: usize) -> Result<Vec<ArtJob>> {
        self.with_db(move |conn| {
            let now = unix_now();
            let mut stmt = conn.prepare(
                "SELECT source_id, kind, origins_json, attempts FROM artwork
                 WHERE status = 'pending'
                    OR (status = 'error' AND attempts < ?1 AND updated_at + 600 * attempts < ?2)
                 ORDER BY CASE kind WHEN 'cover' THEN 0 WHEN 'hero' THEN 1 ELSE 2 END, source_id
                 LIMIT ?3",
            )?;
            let mut rows = stmt.query(params![MAX_ATTEMPTS, now, limit as i64])?;
            let mut jobs = Vec::new();
            while let Some(r) = rows.next()? {
                let kind = match r.get::<_, String>(1)?.as_str() {
                    "cover" => ArtKind::Cover,
                    "hero" => ArtKind::Hero,
                    _ => ArtKind::Logo,
                };
                let origins: Vec<ArtRef> = serde_json::from_str(&r.get::<_, String>(2)?)?;
                jobs.push(ArtJob { source_id: r.get(0)?, kind, origins, attempts: r.get(3)? });
            }
            Ok(jobs)
        })
        .await
    }

    pub async fn art_finish(&self, results: Vec<(i64, ArtKind, ArtOutcome)>) -> Result<()> {
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            let now = unix_now();
            for (source_id, kind, outcome) in results {
                match outcome {
                    ArtOutcome::Stored { path, remote_url } => tx.execute(
                        "UPDATE artwork SET status = 'ok', path = ?1, attempts = 0, updated_at = ?2, remote_url = ?5
                         WHERE source_id = ?3 AND kind = ?4",
                        params![path.to_string_lossy(), now, source_id, kind.as_str(), remote_url],
                    )?,
                    ArtOutcome::Missing => tx.execute(
                        "UPDATE artwork SET status = 'missing', updated_at = ?1 WHERE source_id = ?2 AND kind = ?3",
                        params![now, source_id, kind.as_str()],
                    )?,
                    ArtOutcome::Failed(err) => {
                        tracing::debug!(source_id, kind = kind.as_str(), "artwork failed: {err}");
                        tx.execute(
                            "UPDATE artwork SET status = 'error', attempts = attempts + 1, updated_at = ?1
                             WHERE source_id = ?2 AND kind = ?3",
                            params![now, source_id, kind.as_str()],
                        )?
                    }
                };
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// Whether a game exists (checked before processing an image for it).
    pub async fn game_exists(&self, game_id: i64) -> Result<bool> {
        self.with_db(move |conn| {
            Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM games WHERE id = ?1)", [game_id], |r| r.get(0))?)
        })
        .await
    }

    /// Record user-picked artwork for a game. Returns the file of the pick it
    /// replaced, if any, for deletion.
    pub async fn custom_art_set(
        &self,
        game_id: i64,
        kind: ArtKind,
        path: PathBuf,
        size: (u32, u32),
    ) -> Result<Option<PathBuf>> {
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            let exists: bool =
                tx.query_row("SELECT EXISTS(SELECT 1 FROM games WHERE id = ?1)", [game_id], |r| r.get(0))?;
            if !exists {
                return Err(crate::Error::NotFound(format!("game {game_id}")));
            }
            let old: Option<String> = tx
                .query_row(
                    "SELECT path FROM custom_art WHERE game_id = ?1 AND kind = ?2",
                    params![game_id, kind.as_str()],
                    |r| r.get(0),
                )
                .optional()?;
            tx.execute(
                "INSERT INTO custom_art (game_id, kind, path, width, height, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (game_id, kind) DO UPDATE SET path = ?3, width = ?4, height = ?5, updated_at = ?6",
                params![game_id, kind.as_str(), path.to_string_lossy(), size.0, size.1, unix_millis()],
            )?;
            tx.commit()?;
            Ok(old.map(PathBuf::from).filter(|p| *p != path))
        })
        .await
    }

    /// Forget a game's custom artwork. Returns the file it used, for deletion.
    pub async fn custom_art_clear(&self, game_id: i64, kind: ArtKind) -> Result<Option<PathBuf>> {
        self.with_db(move |conn| {
            let path: Option<String> = conn
                .query_row(
                    "DELETE FROM custom_art WHERE game_id = ?1 AND kind = ?2 RETURNING path",
                    params![game_id, kind.as_str()],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(path.map(PathBuf::from))
        })
        .await
    }

    /// Re-queue images previously not found, e.g. after adding a SteamGridDB key.
    pub async fn art_retry_missing(&self) -> Result<usize> {
        self.with_db(|conn| {
            Ok(conn.execute(
                "UPDATE artwork SET status = 'pending', attempts = 0 WHERE status IN ('missing', 'error')",
                [],
            )?)
        })
        .await
    }

    /// Re-queue all fetched artwork across the library (keeps custom user picks intact).
    pub async fn art_refresh_all(&self) -> Result<usize> {
        self.with_db(|conn| Ok(conn.execute("UPDATE artwork SET status = 'pending', attempts = 0", [])?)).await
    }

    /// Re-queue fetched artwork for one game's sources.
    pub async fn art_refresh_game(&self, game_id: i64) -> Result<usize> {
        self.with_db(move |conn| {
            Ok(conn.execute(
                "UPDATE artwork SET status = 'pending', attempts = 0
                 WHERE source_id IN (SELECT id FROM game_sources WHERE game_id = ?1)",
                [game_id],
            )?)
        })
        .await
    }

    /// Game title plus its Steam appid (if it has a Steam source), for artwork search.
    pub async fn game_art_lookup(&self, game_id: i64) -> Result<(String, Option<u32>)> {
        self.with_db(move |conn| {
            let title: String = conn
                .query_row("SELECT title FROM games WHERE id = ?1", [game_id], |r| r.get(0))
                .optional()?
                .ok_or_else(|| crate::Error::NotFound(format!("game {game_id}")))?;
            let steam_appid: Option<String> = conn
                .query_row(
                    "SELECT platform_game_id FROM game_sources WHERE game_id = ?1 AND platform = 'steam' LIMIT 1",
                    [game_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok((title, steam_appid.and_then(|s| s.parse::<u32>().ok())))
        })
        .await
    }
}
