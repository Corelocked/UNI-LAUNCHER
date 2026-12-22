use super::Library;
use crate::util::{normalize_title, sort_title, unix_now};
use crate::{Error, LaunchSpec, PlatformId, Result};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GameEdit {
    Prefer { source: Option<i64> },
    Progress { value: String },
    Coop { value: bool },
    Queue { action: String },
    Access { source: i64, value: Option<String> },
}

fn update_queue(tx: &rusqlite::Transaction<'_>, id: i64, action: &str) -> Result<()> {
    // Keep hidden and temporarily unavailable games in place when moving a visible game.
    let mut stmt = tx.prepare(
        "SELECT id, hidden = 0 AND EXISTS (
            SELECT 1 FROM game_sources s WHERE s.game_id = games.id
            AND (installed = 1 OR owned = 1 OR platform = 'manual' OR access IS NOT NULL))
         FROM games WHERE queue_position IS NOT NULL ORDER BY queue_position, id",
    )?;
    let mut entries =
        stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    let index = entries.iter().position(|(game, _)| *game == id);
    match (action, index) {
        ("add", None) => entries.push((id, true)),
        ("remove", Some(i)) => {
            entries.remove(i);
            tx.execute("UPDATE games SET queue_position = NULL WHERE id = ?1", [id])?;
        }
        ("up", Some(i)) => {
            if let Some(prev) = (0..i).rev().find(|j| entries[*j].1) {
                entries.swap(i, prev);
            }
        }
        ("down", Some(i)) => {
            if let Some(next) = (i + 1..entries.len()).find(|j| entries[*j].1) {
                entries.swap(i, next);
            }
        }
        ("up" | "down" | "add" | "remove", _) => return Ok(()),
        _ => return Err(Error::parse("queue", action)),
    }
    let mut update = tx.prepare("UPDATE games SET queue_position = ?2 WHERE id = ?1 AND queue_position IS NOT ?2")?;
    for (position, (game, _)) in entries.iter().enumerate() {
        update.execute(params![game, position as i64])?;
    }
    Ok(())
}

impl Library {
    pub async fn edit_game(&self, id: i64, edit: GameEdit) -> Result<()> {
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            let count = match edit {
                GameEdit::Prefer { source } => tx.execute(
                    "UPDATE games SET preferred_source = ?2 WHERE id = ?1 AND
                     (?2 IS NULL OR EXISTS(SELECT 1 FROM game_sources WHERE game_id = ?1 AND id = ?2))",
                    params![id, source],
                )?,
                GameEdit::Progress { value } => {
                    if !matches!(value.as_str(), "" | "playing" | "finished" | "paused" | "dropped") {
                        return Err(Error::parse("progress", value));
                    }
                    tx.execute(
                        "UPDATE games SET progress = ?2, finished_at = CASE WHEN ?2 = 'finished'
                         THEN COALESCE(finished_at, ?3) END WHERE id = ?1",
                        params![id, value, unix_now()],
                    )?
                }
                GameEdit::Coop { value } => {
                    tx.execute("UPDATE games SET local_coop = ?2 WHERE id = ?1", params![id, value])?
                }
                GameEdit::Access { source, value } => {
                    if !matches!(value.as_deref(), None | Some("owned" | "subscription")) {
                        return Err(Error::parse("access", "unknown access type"));
                    }
                    tx.execute(
                        "UPDATE game_sources SET access = ?3 WHERE game_id = ?1 AND id = ?2",
                        params![id, source, value],
                    )?
                }
                GameEdit::Queue { action } => {
                    update_queue(&tx, id, &action)?;
                    1
                }
            };
            if count == 0 {
                return Err(Error::NotFound("game or copy".into()));
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn import_titles(&self, platform: PlatformId, titles: String, subscription: bool) -> Result<usize> {
        self.with_db(move |conn| {
            let tx = conn.transaction()?;
            let now = unix_now();
            let mut imported = std::collections::HashSet::new();
            let access = if subscription { "subscription" } else { "owned" };
            let placeholder = serde_json::to_string(&LaunchSpec::Uri { uri: String::new() })?;
            for title in titles.lines().map(str::trim).filter(|t| !t.is_empty()) {
                let key = normalize_title(title);
                if key.is_empty() || title.len() > 512 || platform == PlatformId::Manual {
                    return Err(Error::parse("library import", "choose a store and enter one game title per line"));
                }
                if !imported.insert(key.clone()) {
                    continue;
                }
                let existing = tx
                    .query_row("SELECT id FROM games WHERE dedup_key = ?1 ORDER BY id LIMIT 1", [&key], |r| {
                        r.get::<_, i64>(0)
                    })
                    .optional()?;
                let id = if let Some(id) = existing {
                    id
                } else {
                    tx.execute(
                        "INSERT INTO games(title, sort_title, dedup_key, created_at) VALUES (?1, ?2, ?3, ?4)",
                        params![title, sort_title(title), key, now],
                    )?;
                    tx.last_insert_rowid()
                };
                let changed = tx.execute(
                    "UPDATE game_sources SET access = ?3 WHERE game_id = ?1 AND platform = ?2",
                    params![id, platform.as_str(), access],
                )?;
                if changed == 0 {
                    tx.execute(
                        "INSERT INTO game_sources(game_id, platform, platform_game_id, title, installed,
                            launch_json, last_seen, access)
                         VALUES(?1, ?2, 'catalog:' || lower(hex(randomblob(16))), ?3, 0, ?4, ?5, ?6)",
                        params![id, platform.as_str(), title, placeholder, now, access],
                    )?;
                }
            }
            tx.commit()?;
            Ok(imported.len())
        })
        .await
    }
}
