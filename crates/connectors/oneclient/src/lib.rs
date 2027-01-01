//! Polyfrost OneClient connector.
//!
//! * Settings: `%APPDATA%\Polyfrost\OneClient\settings.json`; its `data_dir`
//!   (when set) points to where clusters and `user_data.db` live.
//! * Clusters: read **read-only** from the `clusters` table of `user_data.db`
//!   (name, folder, Minecraft version, loader, last played, total playtime in
//!   seconds), falling back to listing `<data_dir>/clusters/` folders.
//! * Launch: `oneclient_app.exe --launch <folder>`, OneClient's own
//!   per-cluster shortcut command (added in OneClient 2.15.0). Older builds
//!   ignore the flag and just open OneClient.
//!
//! We never read `auth.json`: account tokens stay with OneClient.

mod art;

pub use art::{cached_version_art, instance_art};

use serde::Deserialize;
use std::path::{Path, PathBuf};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct OneClientConnector {
    /// Override for `%APPDATA%\Polyfrost\OneClient` (tests).
    pub config_dir: Option<PathBuf>,
    /// Override for the executable (tests).
    pub exe: Option<PathBuf>,
}

impl PlatformConnector for OneClientConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Oneclient
    }

    fn client_app(&self) -> Option<ClientApp> {
        let data_dir = default_config_dir().and_then(|c| read_data_dir(&c));
        self.exe
            .clone()
            .or_else(exe_from_protocol)
            .or_else(|| data_dir.map(|d| d.join("oneclient_app.exe")))
            .filter(|p| p.is_file())
            .map(ClientApp::Exe)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Official,
            launch_granularity: LaunchGranularity::Game,
            uninstall: Support::None,
        }
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        // Instances live in OneClient's database (written through its WAL).
        let Some(config_dir) = self.config_dir.clone().or_else(default_config_dir).filter(|d| d.is_dir()) else {
            return Vec::new();
        };
        let data_dir = read_data_dir(&config_dir).unwrap_or(config_dir);
        vec![WatchDir::new(data_dir, &["db", "db-wal"])]
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(config_dir) = self.config_dir.clone().or_else(default_config_dir).filter(|d| d.is_dir()) else {
            return Ok(Discovery::default());
        };
        let data_dir = read_data_dir(&config_dir).unwrap_or_else(|| config_dir.clone());
        let exe = self
            .exe
            .clone()
            .or_else(exe_from_protocol)
            .or_else(|| Some(data_dir.join("oneclient_app.exe")))
            .filter(|p| p.is_file());
        let mut discovery = Discovery { client_found: exe.is_some(), ..Default::default() };
        let Some(exe) = exe else { return Ok(discovery) };

        let clusters = match read_clusters_db(&data_dir.join("user_data.db")) {
            Ok(c) => c,
            Err(e) => {
                discovery
                    .warnings
                    .push(format!("OneClient database not readable ({e}); listing cluster folders instead"));
                list_cluster_folders(&data_dir.join("clusters"))
            }
        };
        // Instances created but not downloaded yet aren't playable; they show
        // up once OneClient has downloaded them (the folder watch rescans).
        for c in clusters.into_iter().filter(|c| c.stage != Some(0)) {
            let mut game = DiscoveredGame::new(
                &c.folder_name,
                &c.name,
                LaunchSpec::exec(&exe, ["--launch".to_string(), c.folder_name.clone()]),
            );
            game.group_by_title = false;
            let cluster_dir = data_dir.join("clusters").join(&c.folder_name);
            // OneClient starts the game JVM with the cluster folder as --gameDir.
            game.process.jvm_game_dirs.push(cluster_dir.clone());
            // The modpack's own images come first. Only files that exist are
            // listed, so art is fetched again once OneClient adds one.
            // `cover_path` is a file name inside the cluster folder.
            let own_file = |p: PathBuf| Some(p).filter(|p| p.is_file()).map(|path| ArtRef::File { path });
            let own_cover = c.cover_path.as_ref().and_then(|p| own_file(cluster_dir.join(p)));
            let own_icon = own_file(cluster_dir.join(".oneclient").join("modpack-icon.png"));
            game.install_dir = Some(cluster_dir).filter(|d| d.is_dir());
            let mut subtitle = format!("Minecraft {}", c.mc_version.as_deref().unwrap_or("?"));
            if let Some(loader) = c.loader.and_then(loader_name) {
                subtitle.push_str(" · ");
                subtitle.push_str(loader);
            }
            game.subtitle = Some(subtitle);
            game.last_played = c.last_played;
            game.playtime_secs = c.overall_played.filter(|&s| s > 0);
            // Then the version's update art exactly as OneClient shows it (its
            // local cache), then Mojang's own images for the version.
            let cached = art::version_art_in(&data_dir, c.mc_version.as_deref()).map(|path| ArtRef::File { path });
            let mojang = ArtRef::MinecraftVersion { version: c.mc_version.clone() };
            let sgdb = ArtRef::SteamGridDb { title: "Minecraft".into(), steam_appid: None };
            let version_art: Vec<ArtRef> = cached.into_iter().chain([mojang, sgdb.clone()]).collect();
            // The square icon survives the crop to a portrait card; covers are
            // wide screenshots, which suit the banner.
            let cover = own_icon.iter().chain(&own_cover).chain(&version_art).cloned().collect();
            let hero = own_cover.iter().chain(&own_icon).chain(&version_art).cloned().collect();
            game.art = ArtHints { cover, hero, logo: vec![sgdb] };
            discovery.games.push(game);
        }
        Ok(discovery)
    }
}

#[derive(Debug, PartialEq)]
struct Cluster {
    name: String,
    folder_name: String,
    mc_version: Option<String>,
    loader: Option<i64>,
    stage: Option<i64>,
    last_played: Option<i64>,
    overall_played: Option<i64>,
    /// Cover image set in OneClient: a file name inside the cluster folder.
    cover_path: Option<String>,
}

/// OneClient's `GameLoader` discriminants.
fn loader_name(id: i64) -> Option<&'static str> {
    match id {
        1 => Some("Forge"),
        2 => Some("NeoForge"),
        3 => Some("Quilt"),
        4 => Some("Fabric"),
        5 => Some("Ornithe"),
        _ => None, // 0 = vanilla
    }
}

fn read_clusters_db(path: &Path) -> std::result::Result<Vec<Cluster>, String> {
    if !path.is_file() {
        return Err("user_data.db not found".into());
    }
    let conn = ugl_core::util::open_sqlite_read_only(path)?;
    let mut stmt = conn
        .prepare(
            "SELECT name, folder_name, mc_version, mc_loader, stage, last_played, overall_played, cover_path
             FROM clusters ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Cluster {
                name: r.get(0)?,
                folder_name: r.get(1)?,
                mc_version: r.get::<_, Option<String>>(2)?.filter(|v| v != "unknown"),
                loader: r.get(3)?,
                stage: r.get(4)?,
                last_played: r
                    .get::<_, Option<String>>(5)?
                    .and_then(|s| OffsetDateTime::parse(&s, &Rfc3339).ok())
                    .map(OffsetDateTime::unix_timestamp),
                overall_played: r.get(6)?,
                cover_path: r.get::<_, Option<String>>(7)?.filter(|p| !p.is_empty()),
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<std::result::Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn list_cluster_folders(dir: &Path) -> Vec<Cluster> {
    let mut clusters: Vec<Cluster> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let folder = e.file_name().to_string_lossy().into_owned();
            Cluster {
                name: folder.clone(),
                folder_name: folder,
                mc_version: None,
                loader: None,
                stage: None,
                last_played: None,
                overall_played: None,
                cover_path: None,
            }
        })
        .collect();
    clusters.sort_by(|a, b| a.name.cmp(&b.name));
    clusters
}

#[derive(Deserialize)]
struct Settings {
    data_dir: Option<String>,
}

fn read_data_dir(config_dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(config_dir.join("settings.json")).ok()?;
    let settings: Settings = serde_json::from_str(&text).ok()?;
    settings.data_dir.map(PathBuf::from).filter(|p| p.is_dir())
}

fn default_config_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Polyfrost").join("OneClient"))
    } else {
        None
    }
}

/// `HKCU\Software\Classes\oneclient\shell\open\command` = `"C:\...\oneclient_app.exe" "%1"`.
#[cfg(windows)]
fn exe_from_protocol() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CLASSES_ROOT;
    let cmd: String =
        RegKey::predef(HKEY_CLASSES_ROOT).open_subkey(r"oneclient\shell\open\command").ok()?.get_value("").ok()?;
    first_command_token(&cmd).map(PathBuf::from)
}

#[cfg(not(windows))]
fn exe_from_protocol() -> Option<PathBuf> {
    None
}

fn first_command_token(cmd: &str) -> Option<String> {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        rest.split_once('"').map(|(exe, _)| exe.to_string())
    } else {
        cmd.split_whitespace().next().map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_protocol_command() {
        assert_eq!(
            first_command_token(r#""D:\OneClient\oneclient_app.exe" "%1""#).as_deref(),
            Some(r"D:\OneClient\oneclient_app.exe")
        );
    }

    #[test]
    fn reads_clusters_from_db_and_launches_by_folder() {
        let root = std::env::temp_dir().join(format!("ugl-oneclient test {}", std::process::id()));
        let data = root.join("data dir");
        std::fs::create_dir_all(data.join("clusters/26.3 Fabric")).unwrap();
        let pack = data.join("clusters").join("Realmbound");
        std::fs::create_dir_all(pack.join(".oneclient")).unwrap();
        let (pack_cover, pack_icon) = (pack.join("cover-1.png"), pack.join(".oneclient").join("modpack-icon.png"));
        std::fs::write(&pack_cover, b"").unwrap();
        std::fs::write(&pack_icon, b"").unwrap();
        let exe = data.join("oneclient_app.exe");
        std::fs::write(&exe, b"").unwrap();
        std::fs::write(root.join("settings.json"), serde_json::json!({ "data_dir": data }).to_string()).unwrap();
        {
            let db = rusqlite::Connection::open(data.join("user_data.db")).unwrap();
            db.execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE clusters (id INTEGER PRIMARY KEY, name TEXT, folder_name TEXT, mc_version TEXT,
                    mc_loader INTEGER, stage INTEGER, last_played TEXT, overall_played INTEGER, cover_path TEXT);
                 INSERT INTO clusters VALUES (7, '26.3 Fabric', '26.3 Fabric', '26.3', 4, 3,
                    '2026-11-30T13:36:16.556923300+00:00', 18768, NULL);
                 INSERT INTO clusters VALUES (10, 'Realmbound', 'Realmbound', '1.21.1', 2, 3, NULL, 0, 'cover-1.png');
                 INSERT INTO clusters VALUES (11, 'Gone', 'Gone', '1.21.1', 2, 3, NULL, 0, 'deleted.png');
                 -- created in OneClient but never downloaded: not listed
                 INSERT INTO clusters VALUES (8, '1.8.9 Fabric', '1.8.9 Fabric', '1.8.9', 4, 0, NULL, 0, NULL);",
            )
            .unwrap();
        }

        let found =
            OneClientConnector { config_dir: Some(root.clone()), exe: Some(exe.clone()) }.discover_installed().unwrap();
        std::fs::remove_dir_all(&root).ok();
        assert!(found.warnings.is_empty(), "{:?}", found.warnings);
        assert_eq!(found.games.len(), 3, "not-downloaded instances are skipped");
        let g = &found.games[0];
        assert_eq!(g.subtitle.as_deref(), Some("Minecraft 26.3 · Fabric"));
        assert_eq!(g.playtime_secs, Some(18768));
        assert!(g.last_played.is_some());
        assert_eq!(g.launch, LaunchSpec::exec(&exe, ["--launch", "26.3 Fabric"]));

        let (cover, icon) = (ArtRef::File { path: pack_cover }, ArtRef::File { path: pack_icon });
        let version = |v: &str| ArtRef::MinecraftVersion { version: Some(v.into()) };
        assert_eq!(g.art.hero[0], version("26.3"), "plain instances keep the version's art");
        let pack = &found.games[1].art;
        assert_eq!(pack.cover[..3], [icon.clone(), cover.clone(), version("1.21.1")]);
        assert_eq!(pack.hero[..3], [cover, icon, version("1.21.1")]);
        assert_eq!(found.games[2].art.cover[0], version("1.21.1"), "a deleted cover falls back");
    }
}
