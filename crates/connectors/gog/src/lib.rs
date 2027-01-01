//! GOG connector.
//!
//! GOG Galaxy and GOG's standalone (offline) installers both register every
//! installed game under `HKLM\SOFTWARE\WOW6432Node\GOG.com\Games\<productId>`
//! (`gameName`, `path`, `exe`, `launchParam`, `workingDir`, `dependsOn`,
//! `uninstallCommand`). DLCs are registered too, with `dependsOn` set to their
//! base game, and are skipped.
//!
//! Launch: through Galaxy when it is installed (`GalaxyClient.exe
//! /command=runGame /gameId=<id> /path=<dir>`, the command Galaxy's own desktop
//! shortcuts use, so cloud saves and Galaxy's overlay keep working); otherwise
//! the game's registered executable directly, which is how DRM-free GOG games
//! are meant to be started. With Galaxy installed that direct start is offered
//! too (`DiscoveredGame::direct`); Galaxy's cloud saves don't run then.
//!
//! Owned games come from Galaxy's own local database (see [`galaxy`]).

mod galaxy;

use std::path::{Path, PathBuf};
use ugl_core::connector::{Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support};
use ugl_core::util::split_command_line;
use ugl_core::{DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct GogConnector {
    /// Override for the registry entries (tests).
    pub entries: Option<Vec<GogEntry>>,
    /// Override for the Galaxy client executable (tests); `Some(None)` = no Galaxy.
    pub galaxy: Option<Option<PathBuf>>,
    /// Override for Galaxy's database (tests).
    pub galaxy_db: Option<PathBuf>,
}

/// One `GOG.com\Games\<id>` registry key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GogEntry {
    pub game_id: String,
    pub name: Option<String>,
    pub path: Option<PathBuf>,
    pub exe: Option<PathBuf>,
    pub launch_param: Option<String>,
    pub working_dir: Option<PathBuf>,
    pub depends_on: Option<String>,
    pub uninstall_command: Option<String>,
}

impl PlatformConnector for GogConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Gog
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
        self.galaxy_exe().map(ClientApp::Exe)
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let entries = self.entries.clone().unwrap_or_else(registry_entries);
        let galaxy = self.galaxy_exe();
        let mut discovery = Discovery { client_found: galaxy.is_some() || !entries.is_empty(), ..Default::default() };
        for entry in &entries {
            if let Some(game) = entry_game(entry, galaxy.as_deref()) {
                discovery.games.push(game);
            }
        }
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title));
        // Without Galaxy, its links (install, store page) have no handler.
        if galaxy.is_some()
            && let Some(db) = self.galaxy_db.clone().or_else(galaxy::default_db).filter(|p| p.is_file())
        {
            match galaxy::read_owned(&db) {
                Ok(owned) => discovery.owned = Some(owned),
                Err(e) => discovery.warnings.push(format!("{}: {e}", db.display())),
            }
        }
        Ok(discovery)
    }
}

impl GogConnector {
    fn galaxy_exe(&self) -> Option<PathBuf> {
        match &self.galaxy {
            Some(over) => over.clone(),
            None => galaxy_client(),
        }
    }
}

fn entry_game(entry: &GogEntry, galaxy: Option<&Path>) -> Option<DiscoveredGame> {
    // DLCs point at their base game.
    if entry.depends_on.as_deref().is_some_and(|d| !d.is_empty() && d != entry.game_id) {
        return None;
    }
    let install = entry.path.clone().filter(|p| p.is_dir())?;
    let title = entry
        .name
        .clone()
        .filter(|n| !n.is_empty())
        .or_else(|| install.file_name().map(|n| n.to_string_lossy().into_owned()))?;

    let exe = entry.exe.clone().filter(|e| e.is_file());
    let direct = exe.map(|exe| LaunchSpec::Exec {
        program: exe,
        args: entry.launch_param.as_deref().map(split_command_line).unwrap_or_default(),
        cwd: entry.working_dir.clone().filter(|d| d.is_dir()),
    });
    let launch = match (galaxy, &direct) {
        (Some(client), _) => LaunchSpec::exec(
            client,
            [
                "/command=runGame".to_string(),
                format!("/gameId={}", entry.game_id),
                format!("/path={}", install.display()),
            ],
        ),
        (None, Some(direct)) => direct.clone(),
        // Registered, but neither Galaxy nor the executable is there to start it.
        (None, None) => return None,
    };

    let mut game = DiscoveredGame::new(entry.game_id.clone(), title, launch);
    game.direct = direct.filter(|_| galaxy.is_some());
    game.install_dir = Some(install);
    game.uninstall = entry
        .uninstall_command
        .as_deref()
        .and_then(command_spec)
        .filter(|spec| matches!(spec, LaunchSpec::Exec { program, .. } if program.is_file()));
    Some(game)
}

/// `"C:\x\unins000.exe" /args` → an exec spec.
fn command_spec(cmd: &str) -> Option<LaunchSpec> {
    let mut parts = split_command_line(cmd);
    if parts.is_empty() {
        return None;
    }
    let program = parts.remove(0);
    Some(LaunchSpec::exec(program, parts))
}

#[cfg(windows)]
fn registry_entries() -> Vec<GogEntry> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\GOG.com\Games") else {
        return Vec::new();
    };
    let text = |k: &RegKey, name: &str| {
        k.get_value::<String, _>(name).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    root.enum_keys()
        .flatten()
        .filter_map(|name| {
            let k = root.open_subkey(&name).ok()?;
            Some(GogEntry {
                game_id: text(&k, "gameID").unwrap_or(name),
                name: text(&k, "gameName"),
                path: text(&k, "path").map(PathBuf::from),
                exe: text(&k, "exe").map(PathBuf::from),
                launch_param: text(&k, "launchParam"),
                working_dir: text(&k, "workingDir").map(PathBuf::from),
                depends_on: text(&k, "dependsOn"),
                uninstall_command: text(&k, "uninstallCommand"),
            })
        })
        .collect()
}

#[cfg(not(windows))]
fn registry_entries() -> Vec<GogEntry> {
    Vec::new()
}

#[cfg(windows)]
fn galaxy_client() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let from_registry = || {
        let k = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\GOG.com\GalaxyClient").ok()?;
        let dir: String = k.open_subkey("paths").ok()?.get_value("client").ok()?;
        let exe: String = k.get_value("clientExecutable").unwrap_or_else(|_| "GalaxyClient.exe".into());
        Some(PathBuf::from(dir).join(exe))
    };
    from_registry().filter(|p| p.is_file()).or_else(|| ugl_core::util::protocol_handler_exe("goggalaxy"))
}

#[cfg(not(windows))]
fn galaxy_client() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (PathBuf, GogEntry) {
        let dir = std::env::temp_dir().join(format!("ugl-gog-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Game.exe");
        let uninstaller = dir.join("unins000.exe");
        std::fs::write(&exe, b"").unwrap();
        std::fs::write(&uninstaller, b"").unwrap();
        let entry = GogEntry {
            game_id: "1207658924".into(),
            name: Some("Unreal Tournament 2004".into()),
            path: Some(dir.clone()),
            exe: Some(exe),
            launch_param: Some(r#"-conf "my settings.ini""#.into()),
            uninstall_command: Some(format!("\"{}\"", uninstaller.display())),
            ..Default::default()
        };
        (dir, entry)
    }

    #[test]
    fn launches_through_galaxy_or_directly() {
        let (dir, entry) = fixture();
        let galaxy = PathBuf::from(r"C:\Galaxy\GalaxyClient.exe");
        let via_galaxy = entry_game(&entry, Some(&galaxy)).unwrap();
        let direct = entry_game(&entry, None).unwrap();
        let dlc = entry_game(&GogEntry { depends_on: Some("1".into()), ..entry.clone() }, None);
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(via_galaxy.title, "Unreal Tournament 2004");
        let LaunchSpec::Exec { program, args, .. } = &via_galaxy.launch else { panic!() };
        assert_eq!(program, &galaxy);
        assert_eq!(args[..2], ["/command=runGame", "/gameId=1207658924"]);

        let LaunchSpec::Exec { program, args, .. } = &direct.launch else { panic!() };
        assert!(program.ends_with("Game.exe"));
        assert_eq!(args, &["-conf", "my settings.ini"]);
        let Some(LaunchSpec::Exec { program, args, .. }) = &direct.uninstall else { panic!() };
        assert!(program.ends_with("unins000.exe") && args.is_empty());

        assert_eq!(via_galaxy.direct.as_ref(), Some(&direct.launch));
        assert_eq!(direct.direct, None);
        assert!(dlc.is_none());
    }
}
