//! Modrinth App. Instances live in `%APPDATA%\ModrinthApp\app.db`; their files
//! are in `<custom dir or settings dir>/profiles/<path>`.

use crate::{Instance, capabilities, env_dir, find_exe, local_image};
use rusqlite::{Connection, Row};
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{LaunchSpec, PlatformId, Result};

/// Since mid-2026 (`instances`); `id` is what the deep link takes.
const INSTANCES_SQL: &str = "SELECT i.path, i.name, i.icon_path, i.install_stage, i.last_played,
        i.submitted_time_played + i.recent_time_played, s.game_version, s.loader, i.id
     FROM instances i LEFT JOIN instance_content_sets s ON s.id = i.applied_content_set_id
     ORDER BY i.created";
/// Older versions, which have no link to start an instance.
const PROFILES_SQL: &str = "SELECT path, name, icon_path, install_stage, last_played,
        submitted_time_played + recent_time_played, game_version, mod_loader, NULL
     FROM profiles ORDER BY created";

#[derive(Debug, Default)]
pub struct ModrinthConnector {
    /// Override for `%APPDATA%\ModrinthApp` (tests).
    pub settings_dir: Option<PathBuf>,
    /// Override for the executable (tests).
    pub exe: Option<PathBuf>,
}

impl ModrinthConnector {
    fn settings_dir(&self) -> Option<PathBuf> {
        self.settings_dir.clone().or_else(|| env_dir("APPDATA", "ModrinthApp")).filter(|d| d.is_dir())
    }

    fn exe(&self) -> Option<PathBuf> {
        self.exe.clone().or_else(|| {
            let known = [env_dir("LOCALAPPDATA", "Modrinth App"), env_dir("ProgramFiles", "Modrinth App")];
            find_exe("Modrinth App.exe", "Modrinth App", known)
        })
    }
}

impl PlatformConnector for ModrinthConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Modrinth
    }

    fn capabilities(&self) -> Capabilities {
        capabilities(Support::Official, LaunchGranularity::Game)
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.exe().map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        // Not the database: the app also keeps its web cache in there.
        let Some(dir) = self.settings_dir() else { return Vec::new() };
        let data_dir = open(&dir).ok().and_then(|c| custom_dir(&c)).unwrap_or(dir);
        Some(data_dir.join("profiles")).filter(|d| d.is_dir()).map(|d| WatchDir::new(d, &[])).into_iter().collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(exe) = self.exe() else { return Ok(Discovery::default()) };
        let mut discovery = Discovery { client_found: true, ..Default::default() };
        let Some(dir) = self.settings_dir().filter(|d| d.join("app.db").is_file()) else { return Ok(discovery) };
        match open(&dir).and_then(|conn| read_instances(&conn, &dir)) {
            Ok(instances) => {
                for (instance, link_id) in instances {
                    let args = link_id.map(|id| format!("modrinth://launch/instance/{id}"));
                    discovery.games.push(instance.into_game(LaunchSpec::exec(&exe, args)));
                }
            }
            Err(e) => discovery.warnings.push(format!("Modrinth App database not readable: {e}")),
        }
        Ok(discovery)
    }
}

fn open(settings_dir: &Path) -> std::result::Result<Connection, String> {
    ugl_core::util::open_sqlite_read_only(&settings_dir.join("app.db"))
}

fn custom_dir(conn: &Connection) -> Option<PathBuf> {
    conn.query_row("SELECT custom_dir FROM settings", [], |r| r.get::<_, Option<String>>(0))
        .ok()
        .flatten()
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
}

fn read_instances(
    conn: &Connection,
    settings_dir: &Path,
) -> std::result::Result<Vec<(Instance, Option<String>)>, String> {
    let data_dir = custom_dir(conn).unwrap_or_else(|| settings_dir.to_path_buf());
    let modern: bool = conn
        .query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'instances')", [], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare(if modern { INSTANCES_SQL } else { PROFILES_SQL }).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| read_row(r, &data_dir)).map_err(|e| e.to_string())?;
    let all = rows.collect::<std::result::Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    Ok(all.into_iter().flatten().collect())
}

/// `None` for instances that are still being installed.
fn read_row(r: &Row<'_>, data_dir: &Path) -> rusqlite::Result<Option<(Instance, Option<String>)>> {
    let stage: String = r.get(3)?;
    if matches!(stage.as_str(), "not_installed" | "pack_installing") {
        return Ok(None);
    }
    let path: String = r.get(0)?;
    let icon = r.get::<_, Option<String>>(2)?.filter(|p| !p.is_empty());
    let art: Vec<_> = icon.and_then(|p| local_image(data_dir.join(p))).into_iter().collect();
    let instance = Instance {
        name: r.get(1)?,
        mc_version: r.get(6)?,
        loader: r.get(7)?,
        game_dir: data_dir.join("profiles").join(&path),
        cover: art.clone(),
        hero: art,
        last_played: r.get(4)?,
        playtime_secs: r.get(5)?,
        id: path,
    };
    Ok(Some((instance, r.get(8)?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{TempDir, version_art};
    use ugl_core::ArtRef;

    fn scan(tmp: &TempDir, sql: &str) -> Discovery {
        Connection::open(tmp.0.join("app.db")).unwrap().execute_batch(sql).unwrap();
        let exe = tmp.write("Modrinth App.exe", "");
        let connector = ModrinthConnector { settings_dir: Some(tmp.0.clone()), exe: Some(exe) };
        assert_eq!(connector.watch_dirs().len(), 1);
        connector.discover_installed().unwrap()
    }

    #[test]
    fn reads_current_schema() {
        let tmp = TempDir::new("modrinth");
        tmp.write("profiles/Cobblemon/options.txt", "");
        let icon = tmp.write("caches/icons/abc.webp", "");
        let sql = format!(
            "CREATE TABLE settings (custom_dir TEXT);
             INSERT INTO settings VALUES (NULL);
             CREATE TABLE instances (id TEXT, path TEXT, applied_content_set_id TEXT, install_stage TEXT, name TEXT,
                icon_path TEXT, created INTEGER, last_played INTEGER, submitted_time_played INTEGER, recent_time_played INTEGER);
             CREATE TABLE instance_content_sets (id TEXT, game_version TEXT, loader TEXT);
             INSERT INTO instance_content_sets VALUES ('s1', '1.21.1', 'neoforge');
             INSERT INTO instances VALUES ('id-1', 'Cobblemon', 's1', 'installed', 'Cobblemon Official', '{}', 1, 1790000000, 60, 30);
             INSERT INTO instances VALUES ('id-2', 'Plain', 's1', 'installed', 'Plain', NULL, 2, NULL, 0, 0);
             INSERT INTO instances VALUES ('id-3', 'Busy', 's1', 'pack_installing', 'Busy', NULL, 3, NULL, 0, 0);",
            icon.display()
        );
        let found = scan(&tmp, &sql);
        assert!(found.warnings.is_empty(), "{:?}", found.warnings);
        assert_eq!(found.games.len(), 2, "unfinished installs are skipped");
        let g = &found.games[0];
        assert_eq!((g.platform_game_id.as_str(), g.title.as_str()), ("Cobblemon", "Cobblemon Official"));
        assert_eq!(g.subtitle.as_deref(), Some("Minecraft 1.21.1 · NeoForge"));
        assert_eq!((g.last_played, g.playtime_secs), (Some(1790000000), Some(90)));
        assert_eq!(g.launch, LaunchSpec::exec(tmp.0.join("Modrinth App.exe"), ["modrinth://launch/instance/id-1"]));
        assert_eq!(g.process.jvm_game_dirs, [tmp.0.join("profiles").join("Cobblemon")]);
        assert_eq!(g.art.cover[0], ArtRef::File { path: icon.clone() });
        assert_eq!(g.art.hero[0], ArtRef::File { path: icon });
        assert!(
            !found.games[1].art.cover.iter().any(|a| matches!(a, ArtRef::File { path } if path.starts_with(&tmp.0)))
        );
        assert!(found.games[1].art.cover.contains(&version_art("1.21.1")));
    }

    #[test]
    fn reads_older_schema_from_a_custom_folder() {
        let tmp = TempDir::new("modrinth-old");
        tmp.write("moved/profiles/Pack/options.txt", "");
        let sql = format!(
            "CREATE TABLE settings (custom_dir TEXT);
             INSERT INTO settings VALUES ('{}');
             CREATE TABLE profiles (path TEXT, name TEXT, icon_path TEXT, install_stage TEXT, last_played INTEGER,
                submitted_time_played INTEGER, recent_time_played INTEGER, game_version TEXT, mod_loader TEXT, created INTEGER);
             INSERT INTO profiles VALUES ('Pack', 'Pack', NULL, 'installed', NULL, 0, 0, '1.20.1', 'vanilla', 1);",
            tmp.0.join("moved").display()
        );
        let g = scan(&tmp, &sql).games.remove(0);
        assert_eq!(g.subtitle.as_deref(), Some("Minecraft 1.20.1"));
        assert_eq!(g.install_dir, Some(tmp.0.join("moved").join("profiles").join("Pack")));
        assert!(matches!(g.launch, LaunchSpec::Exec { args, .. } if args.is_empty()), "opens the app");
    }
}
