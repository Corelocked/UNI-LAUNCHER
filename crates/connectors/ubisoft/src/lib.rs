//! Ubisoft Connect connector.
//!
//! * Installs: `HKLM\SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs\<gameId>`
//!   (`InstallDir`), written by Ubisoft Connect for every installed game.
//! * Titles: the matching installed-apps entry (`Uplay Install <gameId>`),
//!   falling back to the install folder's name.
//! * Launch / uninstall: `uplay://launch/<gameId>/0` and
//!   `uplay://uninstall/<gameId>`, the protocol Ubisoft Connect's own desktop
//!   shortcuts use.

use std::collections::HashMap;
use std::path::PathBuf;
use ugl_core::connector::{Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support};
use ugl_core::{DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct UbisoftConnector {
    /// Override for `(gameId, InstallDir)` registry pairs (tests).
    pub installs: Option<Vec<(String, PathBuf)>>,
    /// Override for titles by game id (tests).
    pub titles: Option<HashMap<String, String>>,
}

impl PlatformConnector for UbisoftConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Ubisoft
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
        client_exe().map(ClientApp::Exe)
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let installs = self.installs.clone().unwrap_or_else(registry_installs);
        let titles = self.titles.clone().unwrap_or_else(uninstall_titles);
        let mut discovery =
            Discovery { client_found: self.installs.is_some() || client_exe().is_some(), ..Default::default() };
        for (id, dir) in installs {
            if !dir.is_dir() {
                continue;
            }
            let title = titles
                .get(&id)
                .cloned()
                .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| format!("Ubisoft game {id}"));
            let launch = LaunchSpec::Uri { uri: format!("uplay://launch/{id}/0") };
            let mut game = DiscoveredGame::new(id.clone(), title, launch);
            game.uninstall = Some(LaunchSpec::Uri { uri: format!("uplay://uninstall/{id}") });
            game.install_dir = Some(dir);
            discovery.games.push(game);
        }
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(discovery)
    }
}

/// Titles from the installed-apps list, keyed by Ubisoft game id.
fn uninstall_titles() -> HashMap<String, String> {
    ugl_core::util::uninstall_entries()
        .into_iter()
        .filter_map(|e| {
            let id = e.key.strip_prefix("Uplay Install ")?.to_string();
            Some((id, e.display_name?))
        })
        .collect()
}

#[cfg(windows)]
fn registry_installs() -> Vec<(String, PathBuf)> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs")
    else {
        return Vec::new();
    };
    root.enum_keys()
        .flatten()
        .filter_map(|id| {
            let dir: String = root.open_subkey(&id).ok()?.get_value("InstallDir").ok()?;
            // Stored with forward slashes and a trailing slash.
            let dir = dir.trim().trim_end_matches(['/', '\\']).replace('/', "\\");
            (!dir.is_empty()).then(|| (id, PathBuf::from(dir)))
        })
        .collect()
}

#[cfg(not(windows))]
fn registry_installs() -> Vec<(String, PathBuf)> {
    Vec::new()
}

#[cfg(windows)]
fn client_exe() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let dir: Option<PathBuf> = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\WOW6432Node\Ubisoft\Launcher")
        .and_then(|k| k.get_value::<String, _>("InstallDir"))
        .ok()
        .map(PathBuf::from);
    dir.into_iter()
        // UbisoftConnect.exe since 2020; upc.exe before.
        .flat_map(|d| [d.join("UbisoftConnect.exe"), d.join("upc.exe")])
        .find(|p| p.is_file())
        .or_else(|| ugl_core::util::protocol_handler_exe("uplay"))
}

#[cfg(not(windows))]
fn client_exe() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_installed_games_with_titles() {
        let root = std::env::temp_dir().join(format!("ugl-ubisoft-test-{}", std::process::id()));
        let named = root.join("Far Cry 5");
        let unnamed = root.join("Anno 1800");
        std::fs::create_dir_all(&named).unwrap();
        std::fs::create_dir_all(&unnamed).unwrap();
        let connector = UbisoftConnector {
            installs: Some(vec![("635".into(), named), ("4553".into(), unnamed), ("1".into(), root.join("removed"))]),
            titles: Some(HashMap::from([("635".into(), "Far Cry® 5".into())])),
        };
        let found = connector.discover_installed().unwrap();
        std::fs::remove_dir_all(&root).ok();

        assert!(found.client_found);
        let titles: Vec<_> = found.games.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Anno 1800", "Far Cry® 5"]);
        assert_eq!(found.games[1].launch, LaunchSpec::Uri { uri: "uplay://launch/635/0".into() });
    }
}
