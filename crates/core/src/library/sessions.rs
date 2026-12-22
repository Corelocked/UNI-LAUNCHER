//! Play sessions recorded by the local process tracker, plus the data the
//! tracker and Discord presence need about each source.
//!
//! Reconciliation with platform-reported totals (no double counting): a
//! source's playtime is the platform's number plus only the local sessions
//! that ended *after* that number last changed (`playtime_reported_at`).
//! Sessions that ended earlier are assumed to be included already.

use super::Library;
use crate::{LaunchSpec, PlatformId, ProcessHints, Result};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use std::path::{Component, Path, PathBuf};

/// Sessions shorter than this (crash on start, a launcher flashing by) are dropped.
pub const MIN_SESSION_SECS: i64 = 30;

/// A source the tracker should watch for.
#[derive(Debug, Clone)]
pub struct TrackTarget {
    pub source_id: i64,
    pub hints: ProcessHints,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionView {
    pub id: i64,
    pub game_id: i64,
    pub source_id: i64,
    pub title: String,
    pub platform: PlatformId,
    pub started_at: i64,
    pub ended_at: i64,
    pub active_secs: i64,
    pub idle_secs: i64,
    /// Still running (or the app stopped before it ended).
    pub open: bool,
}

/// What Discord presence needs to describe a running source.
#[derive(Debug, Clone)]
pub struct PresenceInfo {
    pub game_id: i64,
    pub title: String,
    pub platform: PlatformId,
    pub platform_game_id: String,
    pub hidden: bool,
    /// Public https URL of the cover (or banner) art, when one is known.
    pub image_url: Option<String>,
}

impl Library {
    /// Every installed (or manual) source with the hints used to recognize it running.
    pub async fn track_targets(&self) -> Result<Vec<TrackTarget>> {
        self.with_db(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, platform, install_dir, launch_json, exe_override, process_json
                 FROM game_sources WHERE installed = 1 OR platform = 'manual' OR exe_override IS NOT NULL",
            )?;
            let mut rows = stmt.query([])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                let platform: PlatformId = r.get::<_, String>(1)?.parse()?;
                let install_dir: Option<String> = r.get(2)?;
                let launch: LaunchSpec = serde_json::from_str(&r.get::<_, String>(3)?)?;
                let exe_override: Option<String> = r.get(4)?;
                let mut hints: ProcessHints =
                    r.get::<_, Option<String>>(5)?.map(|j| serde_json::from_str(&j)).transpose()?.unwrap_or_default();
                if hints.is_empty()
                    && let Some(dir) = install_dir.map(PathBuf::from).filter(|d| specific_enough(d))
                {
                    hints.dirs.push(dir);
                }
                if let Some(exe) = exe_override {
                    hints.exes.push(PathBuf::from(exe));
                }
                // A manual entry's program *is* the game (for other platforms it is
                // usually a launcher, which must not count as playing).
                if platform == PlatformId::Manual
                    && let LaunchSpec::Exec { program, .. } = &launch
                    && program.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                {
                    hints.exes.push(program.clone());
                }
                if !hints.is_empty() {
                    out.push(TrackTarget { source_id: r.get(0)?, hints });
                }
            }
            Ok(out)
        })
        .await
    }

    /// Record that a session started (idempotent).
    pub async fn session_open(&self, source_id: i64, started_at: i64) -> Result<()> {
        self.session_write(source_id, started_at, started_at, 0, 0, true).await
    }

    /// Periodic checkpoint so a crash or power loss costs at most one interval.
    pub async fn session_progress(
        &self,
        source_id: i64,
        started_at: i64,
        at: i64,
        active: i64,
        idle: i64,
    ) -> Result<()> {
        self.session_write(source_id, started_at, at, active, idle, true).await
    }

    /// Close a session. Returns false when it was too short to keep.
    pub async fn session_close(
        &self,
        source_id: i64,
        started_at: i64,
        ended_at: i64,
        active: i64,
        idle: i64,
    ) -> Result<bool> {
        if active + idle < MIN_SESSION_SECS {
            self.with_db(move |conn| {
                conn.execute(
                    "DELETE FROM sessions WHERE source_id = ?1 AND started_at = ?2",
                    params![source_id, started_at],
                )?;
                Ok(())
            })
            .await?;
            return Ok(false);
        }
        self.session_write(source_id, started_at, ended_at, active, idle, false).await?;
        Ok(true)
    }

    async fn session_write(
        &self,
        source_id: i64,
        started_at: i64,
        ended_at: i64,
        active: i64,
        idle: i64,
        open: bool,
    ) -> Result<()> {
        self.with_db(move |conn| {
            conn.execute(
                "INSERT INTO sessions (source_id, started_at, ended_at, active_secs, idle_secs, open)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (source_id, started_at) DO UPDATE SET
                    ended_at = excluded.ended_at, active_secs = excluded.active_secs,
                    idle_secs = excluded.idle_secs, open = excluded.open",
                params![source_id, started_at, ended_at, active, idle, open],
            )?;
            Ok(())
        })
        .await
    }

    /// Close sessions left open by a previous run, at their last checkpoint.
    pub async fn sessions_close_stale(&self) -> Result<usize> {
        self.with_db(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM sessions WHERE open = 1 AND active_secs + idle_secs < ?1", [MIN_SESSION_SECS])?;
            let n = tx.execute("UPDATE sessions SET open = 0 WHERE open = 1", [])?;
            tx.commit()?;
            Ok(n)
        })
        .await
    }

    pub async fn session_delete(&self, id: i64) -> Result<()> {
        self.with_db(move |conn| {
            conn.execute("DELETE FROM sessions WHERE id = ?1", [id])?;
            Ok(())
        })
        .await
    }

    /// Most recent sessions, newest first. `limit = None` returns all (for export).
    pub async fn sessions(&self, limit: Option<usize>) -> Result<Vec<SessionView>> {
        self.with_db(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT s.id, g.id, s.source_id, g.title, src.platform, s.started_at, s.ended_at,
                        s.active_secs, s.idle_secs, s.open
                 FROM sessions s
                 JOIN game_sources src ON src.id = s.source_id
                 JOIN games g ON g.id = src.game_id
                 ORDER BY s.started_at DESC LIMIT ?1",
            )?;
            let limit = limit.map(|l| l as i64).unwrap_or(-1);
            let mut rows = stmt.query([limit])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push(SessionView {
                    id: r.get(0)?,
                    game_id: r.get(1)?,
                    source_id: r.get(2)?,
                    title: r.get(3)?,
                    platform: r.get::<_, String>(4)?.parse()?,
                    started_at: r.get(5)?,
                    ended_at: r.get(6)?,
                    active_secs: r.get(7)?,
                    idle_secs: r.get(8)?,
                    open: r.get(9)?,
                });
            }
            Ok(out)
        })
        .await
    }

    pub async fn presence_info(&self, source_id: i64) -> Result<Option<PresenceInfo>> {
        self.with_db(move |conn| {
            let row = conn
                .query_row(
                    "SELECT g.id, g.title, s.platform, s.platform_game_id, g.presence_hidden,
                        (SELECT remote_url FROM artwork a WHERE a.source_id = s.id AND a.status = 'ok'
                            AND a.remote_url IS NOT NULL
                         ORDER BY CASE a.kind WHEN 'cover' THEN 0 WHEN 'hero' THEN 1 ELSE 2 END LIMIT 1)
                     FROM game_sources s JOIN games g ON g.id = s.game_id WHERE s.id = ?1",
                    [source_id],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, bool>(4)?,
                            r.get::<_, Option<String>>(5)?,
                        ))
                    },
                )
                .optional()?;
            row.map(|(game_id, title, platform, platform_game_id, hidden, image_url)| {
                Ok(PresenceInfo { game_id, title, platform: platform.parse()?, platform_game_id, hidden, image_url })
            })
            .transpose()
        })
        .await
    }

    pub async fn set_presence_hidden(&self, game_id: i64, hidden: bool) -> Result<()> {
        self.with_db(move |conn| {
            conn.execute("UPDATE games SET presence_hidden = ?1 WHERE id = ?2", params![hidden, game_id])?;
            Ok(())
        })
        .await
    }
}

/// Per-source session aggregates used by the views and stats.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SessionTotals {
    /// Active seconds not yet included in the platform-reported total.
    pub unreported: i64,
    /// All active seconds recorded locally.
    pub tracked: i64,
    pub last_end: Option<i64>,
    pub count: i64,
}

pub(crate) fn session_totals(conn: &rusqlite::Connection) -> Result<std::collections::HashMap<i64, SessionTotals>> {
    let mut stmt = conn.prepare(
        "SELECT s.source_id,
                SUM(CASE WHEN s.ended_at > COALESCE(src.playtime_reported_at, 0) THEN s.active_secs ELSE 0 END),
                SUM(s.active_secs), MAX(s.ended_at), COUNT(*)
         FROM sessions s JOIN game_sources src ON src.id = s.source_id
         GROUP BY s.source_id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = std::collections::HashMap::new();
    while let Some(r) = rows.next()? {
        out.insert(
            r.get::<_, i64>(0)?,
            SessionTotals { unreported: r.get(1)?, tracked: r.get(2)?, last_end: r.get(3)?, count: r.get(4)? },
        );
    }
    Ok(out)
}

/// Guard against claiming a whole drive or a shared "Games" folder: an
/// install directory needs at least two named components (e.g. `D:\Games\Foo`).
fn specific_enough(dir: &Path) -> bool {
    dir.components().filter(|c| matches!(c, Component::Normal(_))).count() >= 2
}

#[cfg(test)]
mod unit {
    use super::specific_enough;
    use std::path::Path;

    #[test]
    fn install_dirs_must_be_specific() {
        assert!(!specific_enough(Path::new("C:\\")));
        assert!(!specific_enough(Path::new("D:\\Games")));
        assert!(specific_enough(Path::new("D:\\Games\\Hades")));
        assert!(specific_enough(Path::new("/home/me/Games/x")));
    }
}
