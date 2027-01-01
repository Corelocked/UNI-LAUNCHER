//! Epic Games connector.
//!
//! * Classic launcher: one JSON `.item` manifest per install under
//!   `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests` (location also
//!   published in the registry as `EOS\ModSdkMetadataDir`).
//! * New launcher ("eglv2", late 2026): migrates and removes the classic
//!   launcher and keeps installs in its own settings. Its on-disk format has
//!   not been verified against a real install yet, so when it reports games we
//!   surface a warning instead of guessing at the schema.
//!
//! Launching uses the `com.epicgames.launcher://apps/...?action=launch`
//! protocol, which both launcher generations register. Games whose manifest
//! says they need no ownership token and run offline can also start directly.

pub mod account;

use serde::Deserialize;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct EpicConnector {
    pub manifests_dir: Option<PathBuf>,
    pub eglv2_dir: Option<PathBuf>,
}

impl PlatformConnector for EpicConnector {
    fn client_app(&self) -> Option<ClientApp> {
        ugl_core::util::protocol_handler_exe("com.epicgames.launcher").map(ClientApp::Exe)
    }

    fn id(&self) -> PlatformId {
        PlatformId::Epic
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
        // Only the install manifests (*.item); nothing else in Epic's folders is read.
        self.manifests_dir
            .clone()
            .or_else(default_manifests_dir)
            .filter(|d| d.is_dir())
            .map(|d| WatchDir::new(d, &["item"]))
            .into_iter()
            .collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let manifests = self.manifests_dir.clone().or_else(default_manifests_dir);
        let eglv2 = self.eglv2_dir.clone().or_else(default_eglv2_dir).filter(|d| d.is_dir());
        let mut discovery = Discovery {
            client_found: protocol_registered() || manifests.as_deref().is_some_and(Path::is_dir) || eglv2.is_some(),
            ..Default::default()
        };

        if let Some(dir) = manifests.filter(|d| d.is_dir()) {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("item")) {
                    continue;
                }
                match read_item(&path) {
                    Ok(Some(game)) => discovery.games.push(game),
                    Ok(None) => {}
                    Err(e) => discovery.warnings.push(format!("{}: {e}", path.display())),
                }
            }
        }

        if let Some(dir) = eglv2 {
            let count = eglv2_game_count(&dir);
            if count > 0 && discovery.games.is_empty() {
                discovery.warnings.push(format!(
                    "The new Epic Games launcher reports {count} installed game(s), but its install format is not supported yet. \
                     They will appear once that format is verified."
                ));
            }
        }
        Ok(discovery)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Item {
    display_name: Option<String>,
    app_name: String,
    install_location: Option<String>,
    catalog_namespace: Option<String>,
    catalog_item_id: Option<String>,
    main_game_app_name: Option<String>,
    #[serde(default)]
    app_categories: Vec<String>,
    #[serde(rename = "bIsIncompleteInstall", default)]
    incomplete: bool,
    launch_executable: Option<String>,
    launch_command: Option<String>,
    /// "true"/"false" as text (or a plain boolean).
    ownership_token: Option<serde_json::Value>,
    #[serde(rename = "bCanRunOffline", default)]
    can_run_offline: bool,
    #[serde(rename = "bRequiresAuth", default)]
    requires_auth: bool,
}

fn read_item(path: &Path) -> std::result::Result<Option<DiscoveredGame>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    parse_item(&text)
}

/// The game's own program, only when its manifest clearly says Epic isn't
/// needed: no ownership token, no sign-in, runs offline.
fn direct_launch(item: &Item, install: &Path) -> Option<LaunchSpec> {
    let token_free = match item.ownership_token.as_ref()? {
        serde_json::Value::Bool(b) => !b,
        serde_json::Value::String(s) => s.eq_ignore_ascii_case("false"),
        _ => false,
    };
    if !token_free || !item.can_run_offline || item.requires_auth {
        return None;
    }
    let program = ugl_core::util::join_inside(install, item.launch_executable.as_deref()?).filter(|p| p.is_file())?;
    let args = item.launch_command.as_deref().map(ugl_core::util::split_command_line).unwrap_or_default();
    Some(LaunchSpec::exec(program, args))
}

fn parse_item(text: &str) -> std::result::Result<Option<DiscoveredGame>, String> {
    let mut item: Item = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let is_game = item.app_categories.iter().any(|c| c.eq_ignore_ascii_case("games"));
    let is_dlc = item.main_game_app_name.as_deref().is_some_and(|m| m != item.app_name);
    let install = item.install_location.take().map(PathBuf::from).filter(|p| p.is_dir());
    if !is_game || is_dlc || item.incomplete || install.is_none() {
        return Ok(None);
    }
    let direct = install.as_deref().and_then(|dir| direct_launch(&item, dir));
    let (Some(ns), Some(catalog)) = (item.catalog_namespace, item.catalog_item_id) else {
        return Err("manifest has no catalog ids".into());
    };
    let uri = format!(
        "com.epicgames.launcher://apps/{ns}%3A{catalog}%3A{app}?action=launch&silent=true",
        app = item.app_name
    );
    let title = item.display_name.filter(|n| !n.is_empty()).unwrap_or_else(|| item.app_name.clone());
    let mut game = DiscoveredGame::new(item.app_name, title, LaunchSpec::Uri { uri });
    game.direct = direct;
    game.install_dir = install;
    Ok(Some(game))
}

fn eglv2_game_count(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("settings").join("game-settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("games").and_then(|g| g.as_object()).map(|g| g.len()))
        .unwrap_or(0)
}

fn default_eglv2_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("com.epicgames.eglv2"))
}

#[cfg(windows)]
fn default_manifests_dir() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Epic Games\EOS")
        .and_then(|k| k.get_value::<String, _>("ModSdkMetadataDir"))
        .ok()
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join(r"Epic\EpicGamesLauncher\Data\Manifests"))
        })
}

#[cfg(not(windows))]
fn default_manifests_dir() -> Option<PathBuf> {
    None
}

#[cfg(windows)]
fn protocol_registered() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CLASSES_ROOT;
    RegKey::predef(HKEY_CLASSES_ROOT).open_subkey(r"com.epicgames.launcher\shell\open\command").is_ok()
}

#[cfg(not(windows))]
fn protocol_registered() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(categories: &str, main: &str) -> String {
        let dir = std::env::temp_dir().display().to_string().replace('\\', "\\\\");
        format!(
            r#"{{"FormatVersion":0,"bIsIncompleteInstall":false,"LaunchExecutable":"Game.exe",
               "InstallLocation":"{dir}","DisplayName":"Hades","AppName":"Min","MainGameAppName":"{main}",
               "CatalogNamespace":"ns1","CatalogItemId":"cat1","AppCategories":[{categories}]}}"#
        )
    }

    #[test]
    fn parses_games_and_skips_dlc_and_plugins() {
        let game = parse_item(&item(r#""public","games","applications""#, "Min")).unwrap().unwrap();
        assert_eq!(game.title, "Hades");
        assert_eq!(
            game.launch,
            LaunchSpec::Uri { uri: "com.epicgames.launcher://apps/ns1%3Acat1%3AMin?action=launch&silent=true".into() }
        );
        assert!(parse_item(&item(r#""games""#, "OtherMain")).unwrap().is_none(), "DLC");
        assert!(parse_item(&item(r#""plugins""#, "Min")).unwrap().is_none(), "engine plugin");
    }

    #[test]
    fn starts_directly_only_when_epic_is_not_needed() {
        let dir = std::env::temp_dir().join(format!("ugl-epic-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Game.exe"), b"").unwrap();
        let check = |token: &str, offline: bool, exe: &str| {
            let json = format!(
                r#"{{"AppName":"Min","LaunchExecutable":"{exe}","LaunchCommand":"-a b","OwnershipToken":"{token}","bCanRunOffline":{offline}}}"#
            );
            direct_launch(&serde_json::from_str(&json).unwrap(), &dir)
        };
        let free = check("false", true, "Game.exe");
        let blocked =
            [check("true", true, "Game.exe"), check("false", false, "Game.exe"), check("false", true, "../Game.exe")];
        std::fs::remove_dir_all(&dir).ok();
        assert!(matches!(free, Some(LaunchSpec::Exec { args, .. }) if args == ["-a", "b"]));
        assert_eq!(blocked, [None, None, None]);
    }
}
