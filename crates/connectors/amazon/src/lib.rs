//! Amazon Games connector.
//!
//! * Installs: `%LocalAppData%\Amazon Games\Data\Games\Sql\GameInstallInfo.sqlite`
//!   (table `DbSet`: `Id`, `ProductTitle`, `InstallDirectory`, `Installed`),
//!   opened **read-only**.
//! * Launch: `amazon-games://play/<Id>`, the protocol the Amazon Games app's
//!   own desktop shortcuts use.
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

        let found = AmazonConnector { root: Some(root.clone()) }.discover_installed().unwrap();
        std::fs::remove_dir_all(&root).ok();

        assert!(found.client_found && found.warnings.is_empty(), "{:?}", found.warnings);
        assert_eq!(found.games.len(), 1);
        assert_eq!(found.games[0].title, "Fallout 3");
        assert_eq!(found.games[0].launch, LaunchSpec::Uri { uri: "amazon-games://play/amzn1.adg.product.1".into() });
    }
}
