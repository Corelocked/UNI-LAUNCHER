//! itch.io connector.
//!
//! * Installs: the itch app's local database, `%APPDATA%\itch\db\butler.db`,
//!   opened **read-only**. Each installed copy is a "cave" (install folder,
//!   last played, seconds played) joined with its game (title, cover) and
//!   install location.
//! * Launch: `itch://caves/<caveId>/launch`, handled by the itch app (which
//!   picks the right executable, sandbox and prerequisites).
//!
//! * Owned games: the `download_keys` table (one key per purchase or claim).
//!   Installed and owned copies share the id `game:<gameId>`; older versions of
//!   this app used the cave id.
//! * Direct start: only when itch found exactly one native Windows program and
//!   nothing asks for its help (a manifest with actions, per-game settings, or
//!   the sandbox preference), so the user's sandbox is never skipped.
//!
//! The itch app's sign-in data (`profiles` table) is never read.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use ugl_core::connector::{Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct ItchConnector {
    /// Override for `butler.db` (tests).
    pub db: Option<PathBuf>,
}

impl PlatformConnector for ItchConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Itch
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Official,
            launch_granularity: LaunchGranularity::Game,
            uninstall: Support::None,
        }
    }

    fn client_app(&self) -> Option<ClientApp> {
        ugl_core::util::protocol_handler_exe("itch")
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA")
                    .map(|p| PathBuf::from(p).join(r"itch\itch.exe"))
                    .filter(|p| p.is_file())
            })
            .map(ClientApp::Exe)
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(db) = self.db.clone().or_else(default_db).filter(|p| p.is_file()) else {
            return Ok(Discovery::default());
        };
        let mut discovery = Discovery { client_found: true, ..Default::default() };
        match read_caves(&db) {
            Ok(caves) => {
                let sandboxed = sandbox_preferred(&db);
                let mut seen = std::collections::HashSet::new();
                for cave in caves {
                    // A second copy of the same game keeps its own id.
                    let (cave_id, game_id) = (cave.id.clone(), cave.game_id);
                    let Some(mut game) = cave_game(cave, sandboxed) else { continue };
                    if let Some(id) = game_id.filter(|id| seen.insert(*id)) {
                        game.platform_game_id = format!("game:{id}");
                        game.former_id = Some(cave_id);
                    }
                    discovery.games.push(game);
                }
            }
            Err(e) => discovery.warnings.push(format!("{}: {e}", db.display())),
        }
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title));
        match read_owned(&db) {
            Ok(owned) => discovery.owned = Some(owned),
            Err(e) => discovery.warnings.push(format!("{}: {e}", db.display())),
        }
        Ok(discovery)
    }
}

#[derive(Debug)]
struct Cave {
    id: String,
    game_id: Option<i64>,
    title: Option<String>,
    classification: Option<String>,
    cover_url: Option<String>,
    still_cover_url: Option<String>,
    install_dir: Option<PathBuf>,
    last_touched: Option<i64>,
    seconds_run: Option<i64>,
    /// The only program itch found, when it is a native Windows one.
    program: Option<String>,
    /// The user changed how itch starts this copy (sandbox, chosen target...).
    customized: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Verdict {
    base_path: Option<String>,
    #[serde(default)]
    candidates: Option<Vec<Candidate>>,
}

#[derive(Deserialize)]
struct Candidate {
    path: Option<String>,
    flavor: Option<String>,
}

impl Verdict {
    fn only_program(&mut self) -> Option<String> {
        let mut candidates = self.candidates.take()?;
        if candidates.len() != 1 || candidates[0].flavor.as_deref() != Some("windows") {
            return None;
        }
        candidates.remove(0).path
    }
}

/// Whether the itch app is set to sandbox games. Unreadable counts as yes: a
/// direct start must not quietly drop the protection.
fn sandbox_preferred(db: &Path) -> bool {
    let Some(file) = db.parent().and_then(Path::parent).map(|d| d.join("preferences.json")) else { return true };
    match std::fs::read_to_string(&file) {
        Ok(text) => serde_json::from_str::<serde_json::Value>(&text)
            .map_or(true, |v| v.get("isolateApps").is_some_and(|s| s.as_bool() != Some(false))),
        // Never written = the app's defaults (sandbox off).
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Games the account owns or claimed, from the app's download keys.
fn read_owned(path: &Path) -> std::result::Result<Vec<DiscoveredGame>, String> {
    let conn = ugl_core::util::open_sqlite_read_only(path)?;
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT g.id, g.title, g.still_cover_url, g.cover_url
             FROM download_keys k JOIN games g ON g.id = k.game_id
             WHERE g.classification IS NULL OR g.classification IN ('', 'game', 'tool', 'other')
             ORDER BY g.title",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut games = Vec::new();
    for row in rows {
        let (id, title, still, cover) = row.map_err(|e| e.to_string())?;
        let Some(title) = title.filter(|t| !t.trim().is_empty()) else { continue };
        let install = LaunchSpec::Uri { uri: format!("itch://install?game_id={id}") };
        let mut game = DiscoveredGame::new(format!("game:{id}"), title, install.clone());
        game.install = Some(install);
        game.art = art(still, cover);
        games.push(game);
    }
    Ok(games)
}

/// itch covers are 315×250 (or 630×500) landscape thumbnails: a fallback for
/// the wide slot. The still image avoids animated GIFs.
fn art(still: Option<String>, cover: Option<String>) -> ArtHints {
    let url = [still, cover].into_iter().flatten().find(|u| !u.trim().is_empty());
    ArtHints { hero: url.map(|url| ArtRef::Url { url }).into_iter().collect(), ..Default::default() }
}

fn read_caves(path: &Path) -> std::result::Result<Vec<Cave>, String> {
    let conn = ugl_core::util::open_sqlite_read_only(path)?;
    // Older itch versions have no per-game settings.
    let has_settings = conn.prepare("SELECT settings FROM caves LIMIT 0").is_ok();
    let settings = if has_settings { "c.settings" } else { "NULL" };
    let mut stmt = conn
        .prepare(&format!(
            "SELECT c.id, g.title, g.classification, g.cover_url, g.still_cover_url,
                    c.verdict, c.custom_install_folder, l.path, c.install_folder_name,
                    c.last_touched_at, c.seconds_run, c.game_id, {settings}
             FROM caves c
             LEFT JOIN games g ON g.id = c.game_id
             LEFT JOIN install_locations l ON l.id = c.install_location_id
             ORDER BY c.rowid"
        ))
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let text = |i: usize| -> rusqlite::Result<Option<String>> {
                Ok(r.get::<_, Option<String>>(i)?.filter(|s| !s.trim().is_empty()))
            };
            let mut verdict = text(5)?.and_then(|v| serde_json::from_str::<Verdict>(&v).ok());
            let program = verdict.as_mut().and_then(Verdict::only_program);
            let verdict_base = verdict.and_then(|v| v.base_path).filter(|p| !p.is_empty()).map(PathBuf::from);
            let custom = text(6)?.map(PathBuf::from);
            let joined = match (text(7)?, text(8)?) {
                (Some(location), Some(folder)) => Some(Path::new(&location).join(folder)),
                _ => None,
            };
            Ok(Cave {
                id: r.get(0)?,
                title: text(1)?,
                classification: text(2)?,
                cover_url: text(3)?,
                still_cover_url: text(4)?,
                install_dir: [custom, verdict_base, joined].into_iter().flatten().find(|p| p.is_dir()),
                last_touched: text(9)?.and_then(|s| parse_time(&s)),
                seconds_run: r.get::<_, Option<i64>>(10)?.filter(|s| *s > 0),
                game_id: r.get(11)?,
                program,
                customized: text(12)?.is_some_and(|s| !matches!(s.trim(), "{}" | "null")),
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<std::result::Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn cave_game(cave: Cave, sandboxed: bool) -> Option<DiscoveredGame> {
    // Soundtracks, art packs, books and the like are not launchable.
    if cave.classification.as_deref().is_some_and(|c| !matches!(c, "game" | "tool" | "other")) {
        return None;
    }
    let install = cave.install_dir?;
    let title = cave.title.or_else(|| install.file_name().map(|n| n.to_string_lossy().into_owned()))?;
    let launch = LaunchSpec::Uri { uri: format!("itch://caves/{}/launch", cave.id) };
    let mut game = DiscoveredGame::new(cave.id, title, launch);
    let direct = !sandboxed && !cave.customized && !install.join(".itch.toml").exists();
    game.direct = cave
        .program
        .filter(|_| direct)
        .and_then(|p| ugl_core::util::join_inside(&install, &p))
        .filter(|p| p.is_file())
        .map(|p| LaunchSpec::Exec { program: p, args: Vec::new(), cwd: Some(install.clone()) });
    game.install_dir = Some(install);
    game.last_played = cave.last_touched;
    game.playtime_secs = cave.seconds_run;
    game.art = art(cave.still_cover_url, cave.cover_url);
    Some(game)
}

/// butler stores times as `2024-03-01 12:34:56.789+00:00` or RFC 3339.
fn parse_time(s: &str) -> Option<i64> {
    use time::OffsetDateTime;
    use time::format_description::well_known::Rfc3339;
    let s = s.trim();
    let rfc =
        if s.len() > 10 && s.as_bytes()[10] == b' ' { format!("{}T{}", &s[..10], &s[11..]) } else { s.to_string() };
    let has_offset = rfc.ends_with('Z') || rfc.get(10..).is_some_and(|t| t.contains(['+', '-']));
    let rfc = if has_offset { rfc } else { format!("{rfc}Z") };
    OffsetDateTime::parse(&rfc, &Rfc3339).ok().map(OffsetDateTime::unix_timestamp)
}

fn default_db() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join(r"itch\db\butler.db"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_installed_caves() {
        // The app keeps the database in `db`, next to `preferences.json`.
        let root = std::env::temp_dir().join(format!("ugl-itch-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("db")).unwrap();
        let apps = root.join("apps");
        std::fs::create_dir_all(apps.join("celeste").join("bin")).unwrap();
        let exe = apps.join("celeste").join("bin").join("celeste.exe");
        std::fs::write(&exe, b"").unwrap();
        std::fs::create_dir_all(apps.join("ost")).unwrap();
        let db = root.join("db").join("butler.db");
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(&format!(
                "CREATE TABLE games (id INTEGER, title TEXT, classification TEXT, cover_url TEXT, still_cover_url TEXT);
                 CREATE TABLE install_locations (id TEXT, path TEXT);
                 CREATE TABLE caves (id TEXT, game_id INTEGER, verdict TEXT, custom_install_folder TEXT,
                                     install_location_id TEXT, install_folder_name TEXT, last_touched_at DATETIME, seconds_run INTEGER, settings TEXT);
                 CREATE TABLE download_keys (id INTEGER, game_id INTEGER, owner_id INTEGER);
                 INSERT INTO download_keys VALUES (1, 1, 5), (2, 2, 5), (3, 3, 5);
                 INSERT INTO games VALUES (3, 'A Short Hike', 'game', NULL, NULL);
                 INSERT INTO games VALUES (1, 'Celeste Classic', 'game', 'https://img.itch.zone/c.gif', 'https://img.itch.zone/c.png');
                 INSERT INTO games VALUES (2, 'Celeste OST', 'soundtrack', NULL, NULL);
                 INSERT INTO install_locations VALUES ('loc', '{apps}');
                 INSERT INTO caves VALUES ('cave-1', 1, '{{\"basePath\":\"\",\"candidates\":[{{\"path\":\"bin/celeste.exe\",\"flavor\":\"windows\"}}]}}', NULL, 'loc', 'celeste', '2024-03-01 12:00:00.5+00:00', 3600, '{{}}');
                 INSERT INTO caves VALUES ('cave-2', 2, NULL, NULL, 'loc', 'ost', NULL, 0, NULL);
                 INSERT INTO caves VALUES ('cave-3', 1, NULL, NULL, 'loc', 'deleted', NULL, 0, NULL);",
                apps = apps.display()
            ))
            .unwrap();
        }

        let connector = ItchConnector { db: Some(db.clone()) };
        let found = connector.discover_installed().unwrap();
        std::fs::write(root.join("preferences.json"), r#"{"isolateApps":true}"#).unwrap();
        let sandboxed = connector.discover_installed().unwrap();
        std::fs::write(root.join("preferences.json"), r#"{"isolateApps":false}"#).unwrap();
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(r#"UPDATE caves SET settings = '{"sandbox":true}' WHERE id = 'cave-1'"#, [])
            .unwrap();
        let customized = connector.discover_installed().unwrap();
        std::fs::remove_dir_all(&root).ok();

        assert!(found.client_found && found.warnings.is_empty(), "{:?}", found.warnings);
        assert_eq!(found.games.len(), 1);
        let g = &found.games[0];
        assert_eq!(g.title, "Celeste Classic");
        assert_eq!((g.platform_game_id.as_str(), g.former_id.as_deref()), ("game:1", Some("cave-1")));
        assert!(matches!(&g.direct, Some(LaunchSpec::Exec { program, .. }) if *program == exe), "{:?}", g.direct);
        assert_eq!(sandboxed.games[0].direct, None, "the sandbox preference is respected");
        assert_eq!(customized.games[0].direct, None, "per-game settings are respected");
        let owned: Vec<_> = found.owned.as_ref().unwrap().iter().map(|g| g.platform_game_id.as_str()).collect();
        assert_eq!(owned, ["game:3", "game:1"], "owned games by title, without the soundtrack");
        assert_eq!(g.launch, LaunchSpec::Uri { uri: "itch://caves/cave-1/launch".into() });
        assert_eq!(g.playtime_secs, Some(3600));
        assert_eq!(g.last_played, Some(1_709_294_400));
        assert_eq!(g.art.hero, [ArtRef::Url { url: "https://img.itch.zone/c.png".into() }]);
    }
}
