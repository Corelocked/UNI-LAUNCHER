//! itch.io connector.
//!
//! * Installs: the itch app's local database, `%APPDATA%\itch\db\butler.db`,
//!   opened **read-only**. Each installed copy is a "cave" (install folder,
//!   last played, seconds played) joined with its game (title, cover) and
//!   install location.
//! * Launch: `itch://caves/<caveId>/launch`, handled by the itch app (which
//!   picks the right executable, sandbox and prerequisites).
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
            Ok(caves) => discovery.games = caves.into_iter().filter_map(cave_game).collect(),
            Err(e) => discovery.warnings.push(format!("{}: {e}", db.display())),
        }
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(discovery)
    }
}

#[derive(Debug)]
struct Cave {
    id: String,
    title: Option<String>,
    classification: Option<String>,
    cover_url: Option<String>,
    still_cover_url: Option<String>,
    install_dir: Option<PathBuf>,
    last_touched: Option<i64>,
    seconds_run: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Verdict {
    base_path: Option<String>,
}

fn read_caves(path: &Path) -> std::result::Result<Vec<Cave>, String> {
    let conn = ugl_core::util::open_sqlite_read_only(path)?;
    let mut stmt = conn
        .prepare(
            "SELECT c.id, g.title, g.classification, g.cover_url, g.still_cover_url,
                    c.verdict, c.custom_install_folder, l.path, c.install_folder_name,
                    c.last_touched_at, c.seconds_run
             FROM caves c
             LEFT JOIN games g ON g.id = c.game_id
             LEFT JOIN install_locations l ON l.id = c.install_location_id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let text = |i: usize| -> rusqlite::Result<Option<String>> {
                Ok(r.get::<_, Option<String>>(i)?.filter(|s| !s.trim().is_empty()))
            };
            let verdict_base = text(5)?
                .and_then(|v| serde_json::from_str::<Verdict>(&v).ok())
                .and_then(|v| v.base_path)
                .map(PathBuf::from);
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
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<std::result::Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn cave_game(cave: Cave) -> Option<DiscoveredGame> {
    // Soundtracks, art packs, books and the like are not launchable.
    if cave.classification.as_deref().is_some_and(|c| !matches!(c, "game" | "tool" | "other")) {
        return None;
    }
    let install = cave.install_dir?;
    let title = cave.title.or_else(|| install.file_name().map(|n| n.to_string_lossy().into_owned()))?;
    let launch = LaunchSpec::Uri { uri: format!("itch://caves/{}/launch", cave.id) };
    let mut game = DiscoveredGame::new(cave.id, title, launch);
    game.install_dir = Some(install);
    game.last_played = cave.last_touched;
    game.playtime_secs = cave.seconds_run;
    // itch covers are 315×250 (or 630×500) landscape thumbnails: a fallback
    // for the wide slot. The still image avoids animated GIFs.
    let art: Vec<ArtRef> =
        cave.still_cover_url.into_iter().chain(cave.cover_url).map(|url| ArtRef::Url { url }).take(1).collect();
    game.art = ArtHints { hero: art, ..Default::default() };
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
        let root = std::env::temp_dir().join(format!("ugl-itch-test-{}", std::process::id()));
        let apps = root.join("apps");
        std::fs::create_dir_all(apps.join("celeste")).unwrap();
        std::fs::create_dir_all(apps.join("ost")).unwrap();
        let db = root.join("butler.db");
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(&format!(
                "CREATE TABLE games (id INTEGER, title TEXT, classification TEXT, cover_url TEXT, still_cover_url TEXT);
                 CREATE TABLE install_locations (id TEXT, path TEXT);
                 CREATE TABLE caves (id TEXT, game_id INTEGER, verdict TEXT, custom_install_folder TEXT,
                                     install_location_id TEXT, install_folder_name TEXT, last_touched_at DATETIME, seconds_run INTEGER);
                 INSERT INTO games VALUES (1, 'Celeste Classic', 'game', 'https://img.itch.zone/c.gif', 'https://img.itch.zone/c.png');
                 INSERT INTO games VALUES (2, 'Celeste OST', 'soundtrack', NULL, NULL);
                 INSERT INTO install_locations VALUES ('loc', '{apps}');
                 INSERT INTO caves VALUES ('cave-1', 1, '{{\"basePath\":\"\"}}', NULL, 'loc', 'celeste', '2024-03-01 12:00:00.5+00:00', 3600);
                 INSERT INTO caves VALUES ('cave-2', 2, NULL, NULL, 'loc', 'ost', NULL, 0);
                 INSERT INTO caves VALUES ('cave-3', 1, NULL, NULL, 'loc', 'deleted', NULL, 0);",
                apps = apps.display()
            ))
            .unwrap();
        }

        let found = ItchConnector { db: Some(db) }.discover_installed().unwrap();
        std::fs::remove_dir_all(&root).ok();

        assert!(found.client_found && found.warnings.is_empty(), "{:?}", found.warnings);
        assert_eq!(found.games.len(), 1);
        let g = &found.games[0];
        assert_eq!(g.title, "Celeste Classic");
        assert_eq!(g.launch, LaunchSpec::Uri { uri: "itch://caves/cave-1/launch".into() });
        assert_eq!(g.playtime_secs, Some(3600));
        assert_eq!(g.last_played, Some(1_709_294_400));
        assert_eq!(g.art.hero, [ArtRef::Url { url: "https://img.itch.zone/c.png".into() }]);
    }
}
