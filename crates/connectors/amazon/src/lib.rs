//! Amazon Games connector.
//!
//! * Installs: `%LocalAppData%\Amazon Games\Data\Games\Sql\GameInstallInfo.sqlite`
//!   (table `DbSet`: `Id`, `ProductTitle`, `InstallDirectory`, `Installed`),
//!   opened **read-only**.
//! * Launch: `amazon-games://play/<Id>`, the protocol the Amazon Games app's
//!   own desktop shortcuts use.
//! * Direct start: the program in the game's own `fuel.json`, only when the
//!   file asks for no Amazon sign-in (`AuthScopes`).
//! * Uninstall: the app's own remover, `Amazon Game Remover.exe -m Game -p <Id>`.

use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct AmazonConnector {
    /// Override for `%LocalAppData%\Amazon Games` (tests).
    pub root: Option<PathBuf>,
}

impl PlatformConnector for AmazonConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Amazon
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Official,
            launch_granularity: LaunchGranularity::Game,
            uninstall: Support::Official,
        }
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.root().map(|r| r.join(r"App\Amazon Games.exe")).filter(|p| p.is_file()).map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        // Only the install database itself (not its WAL churn).
        self.root()
            .map(|r| r.join(r"Data\Games\Sql"))
            .filter(|d| d.is_dir())
            .map(|d| WatchDir::new(d, &["sqlite"]))
            .into_iter()
            .collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(root) = self.root() else {
            return Ok(Discovery::default());
        };
        let db = root.join(r"Data\Games\Sql\GameInstallInfo.sqlite");
        let client = root.join(r"App\Amazon Games.exe");
        let mut discovery = Discovery { client_found: client.is_file() || db.is_file(), ..Default::default() };
        if !db.is_file() {
            return Ok(discovery);
        }
        let remover = root.join(r"App\Amazon Game Remover.exe");
        match read_installs(&db) {
            Ok(rows) => {
                for (id, title, dir) in rows {
                    if !dir.is_dir() {
                        continue;
                    }
                    let launch = LaunchSpec::Uri { uri: format!("amazon-games://play/{id}") };
                    let mut game = DiscoveredGame::new(id.clone(), title, launch);
                    game.direct = fuel_launch(&dir);
                    game.install_dir = Some(dir);
                    if remover.is_file() {
                        game.uninstall = Some(LaunchSpec::exec(&remover, ["-m", "Game", "-p", id.as_str()]));
                    }
                    discovery.games.push(game);
                }
            }
            Err(e) => discovery.warnings.push(format!("{}: {e}", db.display())),
        }
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(discovery)
    }
}

impl AmazonConnector {
    fn root(&self) -> Option<PathBuf> {
        self.root
            .clone()
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Amazon Games")))
            .filter(|r| r.is_dir())
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Fuel {
    main: FuelMain,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct FuelMain {
    command: String,
    #[serde(default)]
    args: Option<Vec<String>>,
    #[serde(default)]
    working_subdir_override: Option<String>,
    #[serde(default)]
    auth_scopes: Option<Vec<String>>,
}

/// The game's own start command. Anything unusual (comments in the JSON, a
/// sign-in requirement, odd paths) leaves it to Amazon's app.
fn fuel_launch(dir: &Path) -> Option<LaunchSpec> {
    let text = std::fs::read_to_string(dir.join("fuel.json")).ok()?;
    let main = serde_json::from_str::<Fuel>(text.trim_start_matches('\u{feff}')).ok()?.main;
    if main.auth_scopes.is_some_and(|s| !s.is_empty()) {
        return None;
    }
    let program = ugl_core::util::join_inside(dir, &main.command).filter(|p| p.is_file())?;
    let cwd = match main.working_subdir_override.filter(|s| !s.trim().is_empty()) {
        Some(sub) => ugl_core::util::join_inside(dir, &sub).filter(|d| d.is_dir())?,
        None => program.parent()?.to_path_buf(),
    };
    Some(LaunchSpec::Exec { program, args: main.args.unwrap_or_default(), cwd: Some(cwd) })
}

/// `(Id, ProductTitle, InstallDirectory)` of installed games.
fn read_installs(path: &Path) -> std::result::Result<Vec<(String, String, PathBuf)>, String> {
    let conn = ugl_core::util::open_sqlite_read_only(path)?;
    let mut stmt = conn
        .prepare("SELECT Id, ProductTitle, InstallDirectory FROM DbSet WHERE Installed = 1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let id: String = r.get(0)?;
            let title = r.get::<_, Option<String>>(1)?.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| id.clone());
            Ok((id, title, PathBuf::from(r.get::<_, String>(2)?)))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<std::result::Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_installed_games() {
        let root = std::env::temp_dir().join(format!("ugl-amazon-test-{}", std::process::id()));
        let sql = root.join(r"Data\Games\Sql");
        let game_dir = root.join("Games").join("Fallout 3");
        std::fs::create_dir_all(&sql).unwrap();
        std::fs::create_dir_all(&game_dir).unwrap();
        {
            let conn = rusqlite::Connection::open(sql.join("GameInstallInfo.sqlite")).unwrap();
            conn.execute_batch(&format!(
                "CREATE TABLE DbSet (Id TEXT, ProductTitle TEXT, InstallDirectory TEXT, Installed INTEGER);
                 INSERT INTO DbSet VALUES ('amzn1.adg.product.1', 'Fallout 3', '{}', 1);
                 INSERT INTO DbSet VALUES ('amzn1.adg.product.2', 'Removed', 'C:\\nowhere', 0);",
                game_dir.display()
            ))
            .unwrap();
        }

        std::fs::write(game_dir.join("game.exe"), b"").unwrap();
        let fuel = |scopes: &str| {
            let json = format!(
                r#"{{"SchemaVersion":"2","Main":{{"Command":"game.exe","Args":["-x"],"AuthScopes":[{scopes}]}}}}"#
            );
            std::fs::write(game_dir.join("fuel.json"), json).unwrap();
        };
        fuel(r#""games::prime""#);
        assert_eq!(fuel_launch(&game_dir), None, "needs Amazon's sign-in");
        fuel("");

        let found = AmazonConnector { root: Some(root.clone()) }.discover_installed().unwrap();
        std::fs::remove_dir_all(&root).ok();

        assert!(found.client_found && found.warnings.is_empty(), "{:?}", found.warnings);
        assert_eq!(found.games.len(), 1);
        assert_eq!(found.games[0].title, "Fallout 3");
        assert!(matches!(&found.games[0].direct, Some(LaunchSpec::Exec { args, .. }) if args == &["-x"]));
        assert_eq!(found.games[0].launch, LaunchSpec::Uri { uri: "amazon-games://play/amzn1.adg.product.1".into() });
    }
}
