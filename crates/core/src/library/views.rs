use super::Library;
use super::actions::effective_launch;
use crate::{ArtKind, LaunchSpec, PlatformId, Result, UpdateCheck, UpdateState, UpdateStatus, search};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

/// A cached artwork file. `version` changes whenever the file is rewritten, so
/// the UI can cache-bust the webview's image cache.
#[derive(Debug, Clone, Serialize)]
pub struct ArtImage {
    pub path: String,
    pub version: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct GameView {
    pub id: i64,
    pub title: String,
    /// Normalized title for A–Z ordering (no leading "The", no symbols).
    pub sort_title: String,
    pub preferred_source: Option<i64>,
    pub progress: String,
    pub finished_at: Option<i64>,
    pub queue_position: Option<i64>,
    pub local_coop: bool,
    pub favorite: bool,
    pub hidden: bool,
    /// Never shown in Discord Rich Presence.
    pub presence_hidden: bool,
    pub installed: bool,
    /// Most recent of platform-reported play time, launches and tracked sessions.
    pub last_played: Option<i64>,
    /// Reconciled total across sources (platform-reported + tracked, no double counting).
    pub playtime_secs: Option<i64>,
    pub collections: Vec<i64>,
    pub cover: Option<ArtImage>,
    pub hero: Option<ArtImage>,
    pub logo: Option<ArtImage>,
    /// Art kinds ("cover", "hero", "logo") the user replaced, with the picked image's size.
    pub custom_art: Vec<CustomArt>,
    pub sources: Vec<SourceView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CustomArt {
    pub kind: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceView {
    pub id: i64,
    pub platform: PlatformId,
    /// The platform's own id (Steam appid, Epic AppName, ...).
    pub platform_game_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub installed: bool,
    pub owned: bool,
    pub access: Option<String>,
    pub installed_at: Option<i64>,
    pub install_dir: Option<String>,
    pub can_install: bool,
    pub can_uninstall: bool,
    pub accepts_args: bool,
    /// This copy can start without its store's launcher.
    pub can_direct: bool,
    /// The user's choice for this copy; `None` follows the setting.
    pub launch_direct: Option<bool>,
    pub extra_args: Vec<String>,
    pub exe_override: Option<String>,
    pub last_played: Option<i64>,
    /// Reconciled total: the platform's number plus tracked time it doesn't include yet.
    pub playtime_secs: Option<i64>,
    /// Part of the total the platform itself reported, if any.
    pub reported_secs: Option<i64>,
    /// Active time recorded by this app's tracker (all sessions).
    pub tracked_secs: i64,
    pub sessions: i64,
    /// A pending or running update of this installed copy.
    pub update: Option<crate::UpdateState>,
}

impl Library {
    pub async fn list(&self) -> Result<Vec<GameView>> {
        self.with_db(|conn| load_views(conn)).await
    }

    /// Fuzzy search over titles, subtitles and platform names. Returns game ids, best first.
    pub async fn search(&self, query: String) -> Result<Vec<i64>> {
        self.with_db(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT g.id, g.title || ' ' || COALESCE(group_concat(COALESCE(s.subtitle, ''), ' '), '')
                 FROM games g LEFT JOIN game_sources s ON s.game_id = g.id GROUP BY g.id",
            )?;
            let items = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(search::rank(&query, items))
        })
        .await
    }

    /// Most recently played installed games, for the tray menu: (source id, title).
    pub async fn recent(&self, limit: usize) -> Result<Vec<(i64, String)>> {
        self.with_db(move |conn| {
            let mut stmt = conn.prepare(
                "WITH copies AS (
                    SELECT s.id, g.title, g.id AS game_id,
                        ROW_NUMBER() OVER (PARTITION BY g.id ORDER BY s.installed DESC, (s.id IS g.preferred_source) DESC, s.id) AS priority,
                        MAX(COALESCE(s.last_played, 0), COALESCE(s.launched_at, 0),
                          COALESCE((SELECT MAX(ended_at) FROM sessions WHERE source_id = s.id), 0)) AS played
                    FROM game_sources s JOIN games g ON g.id = s.game_id
                    WHERE (s.installed = 1 OR s.exe_override IS NOT NULL) AND g.hidden = 0 AND
                          (s.installed = 1 OR s.owned = 1 OR s.platform = 'manual' OR s.access IS NOT NULL))
                 SELECT MAX(CASE WHEN priority = 1 THEN id END), title FROM copies
                 GROUP BY game_id HAVING MAX(played) > 0 ORDER BY MAX(played) DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }
}

pub(crate) fn load_views(conn: &Connection) -> Result<Vec<GameView>> {
    let mut games: BTreeMap<i64, GameView> = BTreeMap::new();
    let mut stmt = conn.prepare("SELECT id, title, sort_title, favorite, hidden, presence_hidden, preferred_source, progress, finished_at, queue_position, local_coop FROM games")?;
    for row in stmt.query_map([], |r| {
        Ok(GameView {
            id: r.get(0)?,
            title: r.get(1)?,
            sort_title: r.get(2)?,
            favorite: r.get(3)?,
            hidden: r.get(4)?,
            presence_hidden: r.get(5)?,
            preferred_source: r.get(6)?,
            progress: r.get(7)?,
            finished_at: r.get(8)?,
            queue_position: r.get(9)?,
            local_coop: r.get(10)?,
            installed: false,
            last_played: None,
            playtime_secs: None,
            collections: Vec::new(),
            cover: None,
            hero: None,
            logo: None,
            custom_art: Vec::new(),
            sources: Vec::new(),
        })
    })? {
        let g = row?;
        games.insert(g.id, g);
    }

    // Cached artwork per source.
    let mut art: HashMap<(i64, String), ArtImage> = HashMap::new();
    // Any cached file is shown, including while a newer one is being fetched.
    let mut stmt = conn.prepare("SELECT source_id, kind, path, updated_at FROM artwork WHERE path IS NOT NULL")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        art.insert((r.get(0)?, r.get(1)?), ArtImage { path: r.get(2)?, version: r.get(3)? });
    }

    let direct_by_default = super::settings::direct_by_default(conn)?;
    let totals = super::sessions::session_totals(conn)?;
    let mut stmt = conn.prepare(
        "SELECT id, game_id, platform, title, subtitle, installed, owned, install_dir, launch_json,
                uninstall_json IS NOT NULL, install_json IS NOT NULL, extra_args_json, exe_override,
                last_played, launched_at, playtime_secs, update_json, platform_game_id, access, installed_at,
                update_check_json, latest_version, direct_json, launch_via
         FROM game_sources
         WHERE installed = 1 OR owned = 1 OR platform = 'manual' OR access IS NOT NULL
         ORDER BY installed DESC, (exe_override IS NOT NULL AND installed = 0) DESC, (id IS (SELECT preferred_source FROM games WHERE games.id = game_sources.game_id)) DESC,
                  (installed = 0 AND (exe_override IS NOT NULL OR install_json IS NOT NULL)) DESC, id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let game_id: i64 = r.get(1)?;
        let Some(game) = games.get_mut(&game_id) else {
            continue;
        };
        let platform: PlatformId = r.get::<_, String>(2)?.parse()?;
        let direct_json: Option<String> = r.get(22)?;
        let via: Option<String> = r.get(23)?;
        let launch: LaunchSpec =
            effective_launch(&r.get::<_, String>(8)?, direct_json.as_deref(), via.as_deref(), direct_by_default)?;
        let extra_args: Vec<String> =
            r.get::<_, Option<String>>(11)?.map(|j| serde_json::from_str(&j)).transpose()?.unwrap_or_default();
        let source_id: i64 = r.get(0)?;
        let tracked = totals.get(&source_id).copied().unwrap_or_default();
        let platform_played: Option<i64> = r.get(13)?;
        let launched_at: Option<i64> = r.get(14)?;
        let last_played = platform_played.max(launched_at).max(tracked.last_end);
        let reported_secs: Option<i64> = r.get(15)?;
        let playtime_secs = match (reported_secs, tracked.unreported) {
            (None, 0) => None,
            (reported, extra) => Some(reported.unwrap_or(0) + extra),
        };
        let installed: bool = r.get(5)?;
        let exe_override: Option<String> = r.get(12)?;
        let playable = installed || exe_override.is_some();
        let source = SourceView {
            id: source_id,
            platform,
            platform_game_id: r.get(17)?,
            title: r.get(3)?,
            subtitle: r.get(4)?,
            installed: playable,
            owned: r.get(6)?,
            access: r.get(18)?,
            installed_at: r.get(19)?,
            install_dir: r.get(7)?,
            can_install: !playable && r.get::<_, bool>(10)?,
            can_uninstall: installed && r.get::<_, bool>(9)?,
            accepts_args: launch.accepts_extra_args(),
            can_direct: installed && direct_json.is_some(),
            launch_direct: via.map(|v| v == "direct"),
            extra_args,
            exe_override,
            last_played,
            playtime_secs,
            reported_secs,
            tracked_secs: tracked.tracked,
            sessions: tracked.count,
            update: effective_update(
                r.get::<_, Option<String>>(16)?.and_then(|j| serde_json::from_str(&j).ok()),
                r.get::<_, Option<String>>(20)?.and_then(|j| serde_json::from_str(&j).ok()),
                r.get(21)?,
            ),
        };
        game.installed |= source.installed;
        game.last_played = game.last_played.max(last_played);
        // Different platforms track separate play sessions, so they add up.
        if let Some(secs) = source.playtime_secs {
            *game.playtime_secs.get_or_insert(0) += secs;
        }
        // First source with each kind of art wins (sources are installed-first).
        for (kind, slot) in
            [(ArtKind::Cover, &mut game.cover), (ArtKind::Hero, &mut game.hero), (ArtKind::Logo, &mut game.logo)]
        {
            if slot.is_none() {
                *slot = art.get(&(source.id, kind.as_str().to_string())).cloned();
            }
        }
        game.sources.push(source);
    }

    // The user's own picks beat anything fetched.
    let mut stmt = conn.prepare("SELECT game_id, kind, path, width, height, updated_at FROM custom_art")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let Some(g) = games.get_mut(&r.get::<_, i64>(0)?) else {
            continue;
        };
        let kind: String = r.get(1)?;
        let image = Some(ArtImage { path: r.get(2)?, version: r.get(5)? });
        match kind.as_str() {
            "cover" => g.cover = image,
            "hero" => g.hero = image,
            "logo" => g.logo = image,
            _ => continue,
        }
        g.custom_art.push(CustomArt { kind, width: r.get(3)?, height: r.get(4)? });
    }

    let mut stmt = conn.prepare("SELECT collection_id, game_id FROM collection_games ORDER BY collection_id")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(g) = games.get_mut(&r.get::<_, i64>(1)?) {
            g.collections.push(r.get(0)?);
        }
    }

    // Games with no visible source (uninstalled, not owned) are left out.
    Ok(games.into_values().filter(|g| !g.sources.is_empty()).collect())
}

/// What the launcher reports locally wins (it knows about running
/// downloads); otherwise a newer version found online means "available".
fn effective_update(
    local: Option<UpdateState>,
    check: Option<UpdateCheck>,
    latest: Option<String>,
) -> Option<UpdateState> {
    local.or_else(|| {
        let (check, latest) = (check?, latest?);
        crate::is_newer_version(&latest, &check.installed_version).then(|| UpdateState {
            version: Some(latest),
            in_app: check.feed.in_app(),
            open: check.open,
            ..UpdateState::new(UpdateStatus::Available)
        })
    })
}
