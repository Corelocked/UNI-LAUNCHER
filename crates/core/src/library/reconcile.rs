//! Merging connector results into the library tables.
//!
//! Two independent signals per source:
//! * `installed` – owned by the local scan of that platform
//! * `owned`     – owned by the account sync of that platform
//!
//! A source stays in the table when both are false (so favorites, overrides and
//! history survive a reinstall); views simply don't show it.

use crate::util::{normalize_title, sort_title};
use crate::{ArtKind, ArtRef, DiscoveredGame, PlatformId, Result};
use rusqlite::{OptionalExtension, Transaction, params};
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Signal {
    Installed,
    Owned,
}

/// Results of a local scan: everything seen is installed, everything else of
/// this platform is not.
pub(crate) fn installed(tx: &Transaction<'_>, platform: PlatformId, games: &[DiscoveredGame], now: i64) -> Result<()> {
    apply(tx, platform, games, now, Signal::Installed)
}

/// Results of an account sync: everything seen is owned, everything else of
/// this platform is not.
pub(crate) fn owned(tx: &Transaction<'_>, platform: PlatformId, games: &[DiscoveredGame], now: i64) -> Result<()> {
    apply(tx, platform, games, now, Signal::Owned)
}

fn apply(tx: &Transaction<'_>, platform: PlatformId, games: &[DiscoveredGame], now: i64, signal: Signal) -> Result<()> {
    let mut seen = HashSet::with_capacity(games.len());
    for game in games {
        if !seen.insert(game.platform_game_id.as_str()) {
            tracing::warn!(%platform, id = %game.platform_game_id, "duplicate id in results, keeping first");
            continue;
        }
        if let Some(former) = &game.former_id {
            tx.execute(
                "UPDATE game_sources SET platform_game_id = ?1 WHERE platform = ?2 AND platform_game_id = ?3
                   AND NOT EXISTS (SELECT 1 FROM game_sources WHERE platform = ?2 AND platform_game_id = ?1)",
                params![game.platform_game_id, platform.as_str(), former],
            )?;
        }
        let mut existing: Option<(i64, i64, bool)> = tx
            .query_row(
                "SELECT id, game_id, installed FROM game_sources WHERE platform = ?1 AND platform_game_id = ?2",
                params![platform.as_str(), game.platform_game_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        // Promote a manually catalogued title in place the first time a connector recognizes it.
        if existing.is_none() && game.group_by_title {
            existing = tx
                .query_row(
                    "UPDATE game_sources SET platform_game_id = ?1 WHERE id = (
                     SELECT s.id FROM games g JOIN game_sources s ON s.game_id = g.id
                     WHERE g.dedup_key = ?2 AND s.platform = ?3 AND s.platform_game_id LIKE 'catalog:%'
                       AND s.installed = 0 AND s.access IS NOT NULL ORDER BY s.id LIMIT 1
                 ) RETURNING id, game_id, installed",
                    params![game.platform_game_id, normalize_title(&game.title), platform.as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
        }
        let source_id = match existing {
            Some((source_id, game_id, was_installed)) => {
                update_source(tx, source_id, game, now, signal, was_installed)?;
                // Keep a single-source game's title in sync with its store (renames, editions).
                if signal == Signal::Installed || !was_installed {
                    tx.execute(
                        "UPDATE games SET title = ?1, sort_title = ?2
                         WHERE id = ?3 AND (SELECT COUNT(*) FROM game_sources WHERE game_id = ?3) = 1",
                        params![game.title, sort_title(&game.title), game_id],
                    )?;
                }
                source_id
            }
            None => {
                let game_id = match find_group(tx, platform, game)? {
                    Some(id) => id,
                    None => {
                        let key = game.group_by_title.then(|| normalize_title(&game.title));
                        tx.execute(
                            "INSERT INTO games (title, sort_title, dedup_key, created_at) VALUES (?1, ?2, ?3, ?4)",
                            params![game.title, sort_title(&game.title), key, now],
                        )?;
                        tx.last_insert_rowid()
                    }
                };
                insert_source(tx, game_id, platform, game, now, signal)?
            }
        };
        upsert_art(tx, source_id, platform, game, now)?;
    }

    // Everything of this platform we did not see loses this signal.
    let column = match signal {
        Signal::Installed => "installed",
        Signal::Owned => "owned",
    };
    let mut stmt =
        tx.prepare(&format!("SELECT id, platform_game_id FROM game_sources WHERE platform = ?1 AND {column} = 1"))?;
    let stale: Vec<i64> = stmt
        .query_map([platform.as_str()], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|row| match row {
            Ok((id, pid)) if !seen.contains(pid.as_str()) => Some(Ok(id)),
            Ok(_) => None,
            Err(e) => Some(Err(e)),
        })
        .collect::<Result<_, _>>()?;
    for id in stale {
        tx.execute(&format!("UPDATE game_sources SET {column} = 0 WHERE id = ?1"), [id])?;
        if column == "installed" {
            tx.execute("UPDATE game_sources SET update_json = NULL, update_check_json = NULL WHERE id = ?1", [id])?;
        }
    }
    Ok(())
}

fn update_source(
    tx: &Transaction<'_>,
    source_id: i64,
    game: &DiscoveredGame,
    now: i64,
    signal: Signal,
    was_installed: bool,
) -> Result<()> {
    let install_json = game.install.as_ref().map(serde_json::to_string).transpose()?;
    // Platform-reported playtime/last-played never go backwards because one
    // signal lacks them (local Steam scans have no playtime; the API does).
    // `playtime_reported_at` moves only when the reported total changes: local
    // sessions that ended before that moment are already part of the total.
    match signal {
        Signal::Installed => {
            tx.execute(
                "UPDATE game_sources SET title = ?1, subtitle = ?2, installed = 1, install_dir = ?3,
                    launch_json = ?4, uninstall_json = ?5, install_json = COALESCE(?6, install_json),
                    last_played = MAX(COALESCE(?7, 0), COALESCE(last_played, 0)),
                    playtime_reported_at = CASE WHEN ?8 IS NOT NULL AND ?8 IS NOT playtime_secs
                        THEN ?9 ELSE playtime_reported_at END,
                    playtime_secs = COALESCE(?8, playtime_secs), last_seen = ?9, process_json = ?11,
                    update_json = ?12, update_check_json = ?13, direct_json = ?14
                 WHERE id = ?10",
                params![
                    game.title,
                    game.subtitle,
                    path_str(&game.install_dir),
                    serde_json::to_string(&game.launch)?,
                    game.uninstall.as_ref().map(serde_json::to_string).transpose()?,
                    install_json,
                    game.last_played,
                    game.playtime_secs,
                    now,
                    source_id,
                    process_json(game)?,
                    update_json(game)?,
                    update_check_json(game)?,
                    direct_json(game)?
                ],
            )?;
            // MAX(0, NULL->0) leaves 0 for never-played; store NULL instead.
            tx.execute("UPDATE game_sources SET last_played = NULL WHERE id = ?1 AND last_played = 0", [source_id])?;
        }
        Signal::Owned => {
            // The local scan knows install paths and launch commands best; an
            // account sync only fills in what is missing for uninstalled copies.
            if was_installed {
                tx.execute(
                    "UPDATE game_sources SET owned = 1, install_json = COALESCE(?1, install_json),
                        last_played = MAX(COALESCE(?2, 0), COALESCE(last_played, 0)),
                        playtime_reported_at = CASE WHEN ?3 IS NOT NULL AND ?3 IS NOT playtime_secs
                            THEN ?5 ELSE playtime_reported_at END,
                        playtime_secs = COALESCE(?3, playtime_secs)
                     WHERE id = ?4",
                    params![install_json, game.last_played, game.playtime_secs, source_id, now],
                )?;
            } else {
                tx.execute(
                    "UPDATE game_sources SET owned = 1, title = ?1, subtitle = ?2, launch_json = ?3,
                        install_json = COALESCE(?4, install_json),
                        last_played = MAX(COALESCE(?5, 0), COALESCE(last_played, 0)),
                        playtime_reported_at = CASE WHEN ?6 IS NOT NULL AND ?6 IS NOT playtime_secs
                            THEN ?8 ELSE playtime_reported_at END,
                        playtime_secs = COALESCE(?6, playtime_secs)
                     WHERE id = ?7",
                    params![
                        game.title,
                        game.subtitle,
                        serde_json::to_string(&game.launch)?,
                        install_json,
                        game.last_played,
                        game.playtime_secs,
                        source_id,
                        now
                    ],
                )?;
            }
            tx.execute("UPDATE game_sources SET last_played = NULL WHERE id = ?1 AND last_played = 0", [source_id])?;
        }
    }
    Ok(())
}

/// Find an existing game to attach a new source to: same normalized title and
/// no source from this platform yet (two copies on one store are distinct games).
fn find_group(tx: &Transaction<'_>, platform: PlatformId, game: &DiscoveredGame) -> Result<Option<i64>> {
    if !game.group_by_title {
        return Ok(None);
    }
    let key = normalize_title(&game.title);
    Ok(tx
        .query_row(
            "SELECT g.id FROM games g WHERE g.dedup_key = ?1
               AND NOT EXISTS (SELECT 1 FROM game_sources s WHERE s.game_id = g.id AND s.platform = ?2)
             ORDER BY g.id LIMIT 1",
            params![key, platform.as_str()],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn insert_source(
    tx: &Transaction<'_>,
    game_id: i64,
    platform: PlatformId,
    game: &DiscoveredGame,
    now: i64,
    signal: Signal,
) -> Result<i64> {
    let (installed, owned) = match signal {
        Signal::Installed => (true, false),
        Signal::Owned => (false, true),
    };
    tx.execute(
        "INSERT INTO game_sources (game_id, platform, platform_game_id, title, subtitle, installed, owned, install_dir,
            launch_json, uninstall_json, install_json, last_played, playtime_secs, last_seen,
            playtime_reported_at, process_json, update_json, update_check_json, direct_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
            CASE WHEN ?13 IS NULL THEN NULL ELSE ?14 END, ?15, ?16, ?17, ?18)",
        params![
            game_id,
            platform.as_str(),
            game.platform_game_id,
            game.title,
            game.subtitle,
            installed,
            owned,
            path_str(&game.install_dir),
            serde_json::to_string(&game.launch)?,
            game.uninstall.as_ref().map(serde_json::to_string).transpose()?,
            game.install.as_ref().map(serde_json::to_string).transpose()?,
            game.last_played,
            game.playtime_secs,
            now,
            process_json(game)?,
            if installed { update_json(game)? } else { None },
            if installed { update_check_json(game)? } else { None },
            if installed { direct_json(game)? } else { None }
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

fn direct_json(game: &DiscoveredGame) -> Result<Option<String>> {
    Ok(game.direct.as_ref().map(serde_json::to_string).transpose()?)
}

fn update_json(game: &DiscoveredGame) -> Result<Option<String>> {
    Ok(game.update.as_ref().map(serde_json::to_string).transpose()?)
}

fn update_check_json(game: &DiscoveredGame) -> Result<Option<String>> {
    Ok(game.update_check.as_ref().map(serde_json::to_string).transpose()?)
}

fn process_json(game: &DiscoveredGame) -> Result<Option<String>> {
    Ok(if game.process.is_empty() { None } else { Some(serde_json::to_string(&game.process)?) })
}

/// Record the candidate artwork origins for a source. A row is (re)queued
/// only when its origin list changed, so repeated scans cost nothing.
fn upsert_art(
    tx: &Transaction<'_>,
    source_id: i64,
    platform: PlatformId,
    game: &DiscoveredGame,
    now: i64,
) -> Result<()> {
    for kind in ArtKind::ALL {
        let mut origins: Vec<ArtRef> = game.art.get(kind).to_vec();
        // Free high-res fallback for non-Steam multiplatform games via Steam's public catalog.
        let use_steam_search = platform != PlatformId::Steam && !platform.is_minecraft();
        if use_steam_search && !origins.iter().any(|o| matches!(o, ArtRef::SteamTitleSearch { .. })) {
            origins.push(ArtRef::SteamTitleSearch { title: game.title.clone() });
        }
        // Generic last resort: SteamGridDB by title (or appid), if the user configured a key.
        if !origins.iter().any(|o| matches!(o, ArtRef::SteamGridDb { .. })) {
            let steam_appid = (platform == PlatformId::Steam).then(|| game.platform_game_id.parse().ok()).flatten();
            origins.push(ArtRef::SteamGridDb { title: game.title.clone(), steam_appid });
        }
        let json = serde_json::to_string(&origins)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT origins_json FROM artwork WHERE source_id = ?1 AND kind = ?2",
                params![source_id, kind.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        // A signal with no hints of its own (e.g. Epic's local scan) must not
        // overwrite richer origins from another signal (Epic's account sync),
        // or the two would requeue each other on every refresh.
        if game.art.get(kind).is_empty() && current.is_some() {
            continue;
        }
        match current {
            Some(existing) if existing == json => {}
            Some(_) => {
                tx.execute(
                    "UPDATE artwork SET origins_json = ?1, status = 'pending', attempts = 0, updated_at = ?2
                     WHERE source_id = ?3 AND kind = ?4",
                    params![json, now, source_id, kind.as_str()],
                )?;
            }
            None => {
                tx.execute(
                    "INSERT INTO artwork (source_id, kind, origins_json, status, updated_at) VALUES (?1, ?2, ?3, 'pending', ?4)",
                    params![source_id, kind.as_str(), json, now],
                )?;
            }
        }
    }
    Ok(())
}

fn path_str(p: &Option<PathBuf>) -> Option<String> {
    p.as_ref().map(|p| p.to_string_lossy().into_owned())
}
