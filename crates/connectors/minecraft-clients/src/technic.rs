//! Technic Launcher. `%APPDATA%\.technic\installedPacks` lists the modpacks;
//! names and images are in the launcher's own cache (`assets/packs/<slug>`).
//! Technic has no command to start one pack, so launching opens the launcher.

use crate::{Instance, capabilities, env_dir, find_exe, local_image};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{ArtRef, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct TechnicConnector {
    /// Override for `%APPDATA%\.technic` (tests).
    pub home: Option<PathBuf>,
    /// Override for the executable (tests).
    pub exe: Option<PathBuf>,
}

impl TechnicConnector {
    /// The launcher is a single file that can be kept anywhere.
    fn exe(&self) -> Option<PathBuf> {
        self.exe.clone().or_else(|| {
            let known = [
                install_dir_from_registry(),
                env_dir("APPDATA", ".technic"),
                env_dir("USERPROFILE", "Desktop"),
                env_dir("USERPROFILE", "Downloads"),
                env_dir("LOCALAPPDATA", r"Programs\Technic Launcher"),
            ];
            find_exe("TechnicLauncher.exe", "Technic Launcher", known)
        })
    }

    fn root(&self) -> Option<PathBuf> {
        let home = self.home.clone().or_else(|| env_dir("APPDATA", ".technic"))?;
        // `directory` is set when the user moves the packs folder.
        let moved = std::fs::read_to_string(home.join("settings.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
            .and_then(|s| s.directory)
            .map(PathBuf::from)
            .filter(|d| d.is_absolute());
        Some(moved.unwrap_or(home)).filter(|d| d.is_dir())
    }
}

impl PlatformConnector for TechnicConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Technic
    }

    fn capabilities(&self) -> Capabilities {
        capabilities(Support::DeepLink, LaunchGranularity::ClientOnly)
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.exe().map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        let dir = self.root().map(|r| r.join("modpacks")).filter(|d| d.is_dir());
        dir.map(|d| WatchDir::new(d, &[])).into_iter().collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let packs_file = self.root().map(|r| (r.join("installedPacks"), r)).filter(|(f, _)| f.is_file());
        let Some(exe) = self.exe() else {
            let mut discovery = Discovery::default();
            if packs_file.is_some() {
                discovery.warnings.push(
                    "Technic modpacks found, but not TechnicLauncher.exe; put it on the desktop or in Downloads".into(),
                );
            }
            return Ok(discovery);
        };
        let mut discovery = Discovery { client_found: true, ..Default::default() };
        let Some((file, root)) = packs_file else { return Ok(discovery) };
        let store: Store = match std::fs::read_to_string(&file)
            .map_err(|e| e.to_string())
            .and_then(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
        {
            Ok(store) => store,
            Err(e) => {
                discovery.warnings.push(format!("{}: {e}", file.display()));
                return Ok(discovery);
            }
        };
        for (slug, pack) in store.installed_packs {
            let dir = pack_dir(&root, pack.directory.as_deref(), &slug);
            // `bin` appears once a pack has been downloaded.
            if dir.join("bin").is_dir() {
                let launch = LaunchSpec::exec(&exe, [] as [&str; 0]);
                discovery.games.push(instance(slug, dir, &root).into_game(launch));
            }
        }
        Ok(discovery)
    }
}

#[derive(Deserialize)]
struct Settings {
    directory: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Store {
    #[serde(default)]
    installed_packs: BTreeMap<String, InstalledPack>,
}

#[derive(Deserialize)]
struct InstalledPack {
    directory: Option<String>,
}

/// Cached answer of Technic's pack API.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PackInfo {
    display_name: Option<String>,
    minecraft: Option<String>,
}

/// Expand the launcher's two folder placeholders.
fn pack_dir(root: &Path, raw: Option<&str>, slug: &str) -> PathBuf {
    let modpacks = root.join("modpacks");
    match raw {
        None => modpacks.join(slug),
        Some(raw) => {
            if let Some(rest) = raw.strip_prefix(r"%MODPACKS%\") {
                modpacks.join(rest)
            } else if let Some(rest) = raw.strip_prefix(r"launcher\") {
                root.join(rest)
            } else {
                PathBuf::from(raw)
            }
        }
    }
}

fn instance(slug: String, dir: PathBuf, root: &Path) -> Instance {
    let assets = root.join("assets").join("packs").join(&slug);
    let info: PackInfo = std::fs::read_to_string(assets.join("cache.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    // The background is a full picture; logo (wide) and icon are small.
    let art: Vec<ArtRef> =
        ["background.png", "logo.png", "icon.png"].iter().filter_map(|f| local_image(assets.join(f))).collect();
    Instance {
        name: info.display_name.filter(|n| !n.is_empty()).unwrap_or_else(|| slug.clone()),
        id: slug,
        mc_version: info.minecraft.filter(|v| !v.is_empty()),
        game_dir: dir,
        cover: art.clone(),
        hero: art,
        ..Default::default()
    }
}

/// `Software\Technic Launcher` → `InstallLocation`, written by the installer.
#[cfg(windows)]
fn install_dir_from_registry() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|hive| {
        let key = RegKey::predef(hive).open_subkey(r"Software\Technic Launcher").ok()?;
        key.get_value::<String, _>("InstallLocation").ok().map(PathBuf::from)
    })
}

#[cfg(not(windows))]
fn install_dir_from_registry() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::TempDir;

    #[test]
    fn reads_installed_packs() {
        let tmp = TempDir::new("technic");
        tmp.write(
            "installedPacks",
            r#"{"installedPacks":{
                "tekkitmain":{"name":"tekkitmain","build":"recommended","directory":"%MODPACKS%\\tekkitmain"},
                "gone":{"name":"gone","build":"latest","directory":"%MODPACKS%\\gone"}},
                "byIndex":["tekkitmain","gone"],"selected":"tekkitmain"}"#,
        );
        tmp.write("modpacks/tekkitmain/bin/version", "{}");
        tmp.write("assets/packs/tekkitmain/cache.json", r#"{"displayName":"Tekkit Main","minecraft":"1.6.4"}"#);
        let logo = tmp.write("assets/packs/tekkitmain/logo.png", "");
        let background = tmp.write("assets/packs/tekkitmain/background.png", "");

        let connector = TechnicConnector { home: Some(tmp.0.clone()), exe: Some(tmp.write("TechnicLauncher.exe", "")) };
        let found = connector.discover_installed().unwrap();
        assert_eq!(found.games.len(), 1, "packs without files are skipped");
        let g = &found.games[0];
        assert_eq!((g.title.as_str(), g.subtitle.as_deref()), ("Tekkit Main", Some("Minecraft 1.6.4")));
        assert_eq!(g.process.jvm_game_dirs, [tmp.0.join("modpacks").join("tekkitmain")]);
        assert_eq!(g.art.hero[..2], [ArtRef::File { path: background }, ArtRef::File { path: logo }]);
    }
}
