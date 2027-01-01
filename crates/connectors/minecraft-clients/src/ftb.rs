//! FTB App. Data is in `%LOCALAPPDATA%\.ftba`; each instance folder has an
//! `instance.json`. Instances start through `ftb://instance/start/<uuid>`.

use crate::{Instance, capabilities, env_dir, folder_name, local_image, subfolders};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct FtbConnector {
    /// Override for `%LOCALAPPDATA%\.ftba` (tests).
    pub home: Option<PathBuf>,
    /// Override for the executable (tests).
    pub exe: Option<PathBuf>,
}

impl FtbConnector {
    /// The app is started by link, so it counts only when the link works.
    fn exe(&self) -> Option<PathBuf> {
        self.exe.clone().or_else(|| ugl_core::util::protocol_handler_exe("ftb"))
    }

    fn instances_dir(&self) -> Option<PathBuf> {
        let home = self
            .home
            .clone()
            .or_else(|| env_dir("LOCALAPPDATA", ".ftba").filter(|d| d.is_dir()))
            .or_else(|| env_dir("USERPROFILE", ".ftba"))?;
        // The instances folder can be moved in the settings.
        let moved = ["storage", "bin"]
            .iter()
            .find_map(|dir| std::fs::read_to_string(home.join(dir).join("settings.json")).ok())
            .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
            .and_then(|s| s.instance_location)
            .filter(|l| !l.is_empty());
        Some(moved.map_or_else(|| home.join("instances"), |l| home.join(l))).filter(|d| d.is_dir())
    }
}

impl PlatformConnector for FtbConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Ftb
    }

    fn capabilities(&self) -> Capabilities {
        capabilities(Support::Official, LaunchGranularity::Game)
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.exe().map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        self.instances_dir().map(|d| WatchDir::new(d, &[])).into_iter().collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        if self.exe().is_none() {
            return Ok(Discovery::default());
        }
        let mut discovery = Discovery { client_found: true, ..Default::default() };
        for dir in self.instances_dir().iter().flat_map(|d| subfolders(d)) {
            let manifest = dir.join("instance.json");
            let Ok(text) = std::fs::read_to_string(&manifest) else { continue };
            match serde_json::from_str::<Manifest>(&text) {
                // Still downloading, or the download failed.
                Ok(m) if m.install_complete == Some(false) => {}
                Ok(m) => {
                    let uri = format!("ftb://instance/start/{}", m.uuid);
                    discovery.games.push(instance(m, &dir).into_game(LaunchSpec::Uri { uri }));
                }
                Err(e) => discovery.warnings.push(format!("{}: {e}", manifest.display())),
            }
        }
        Ok(discovery)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    instance_location: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    uuid: String,
    name: Option<String>,
    mc_version: Option<String>,
    mod_loader: Option<String>,
    /// Missing in files from older versions.
    install_complete: Option<bool>,
    /// Milliseconds.
    #[serde(default)]
    total_play_time: i64,
    /// Unix seconds.
    #[serde(default)]
    last_played: i64,
}

fn instance(m: Manifest, dir: &Path) -> Instance {
    // `logo` starts with a type byte before the image, which the artwork
    // decoder skips. Older versions kept a plain `folder.jpg`.
    let art: Vec<_> =
        [dir.join(".ftbapp").join("logo"), dir.join("folder.jpg")].into_iter().filter_map(local_image).collect();
    Instance {
        name: m.name.filter(|n| !n.is_empty()).unwrap_or_else(|| folder_name(dir)),
        id: m.uuid,
        mc_version: m.mc_version,
        loader: m.mod_loader,
        game_dir: dir.to_path_buf(),
        cover: art.clone(),
        hero: art,
        last_played: Some(m.last_played),
        playtime_secs: Some(m.total_play_time / 1000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::TempDir;
    use ugl_core::ArtRef;

    #[test]
    fn reads_instances_from_the_configured_folder() {
        let tmp = TempDir::new("ftb");
        let packs = tmp.0.join("packs");
        tmp.write("home/storage/settings.json", serde_json::json!({ "instanceLocation": packs }).to_string());
        tmp.write(
            "packs/ftb stoneblock 4/instance.json",
            r#"{"uuid":"0c1d","id":130,"name":"FTB StoneBlock 4","mcVersion":"1.21.1","modLoader":"neoforge-21.1.1",
                "installComplete":true,"totalPlayTime":120000,"lastPlayed":1790000000}"#,
        );
        tmp.write("packs/half/instance.json", r#"{"uuid":"1","name":"Half","installComplete":false}"#);
        let logo = tmp.write("packs/ftb stoneblock 4/.ftbapp/logo", [0u8, 1, 2]);

        let connector = FtbConnector { home: Some(tmp.0.join("home")), exe: Some(tmp.write("ftb.exe", "")) };
        let found = connector.discover_installed().unwrap();
        assert_eq!(found.games.len(), 1, "incomplete installs are skipped");
        let g = &found.games[0];
        assert_eq!(g.subtitle.as_deref(), Some("Minecraft 1.21.1 · NeoForge"));
        assert_eq!((g.last_played, g.playtime_secs), (Some(1790000000), Some(120)));
        assert_eq!(g.launch, LaunchSpec::Uri { uri: "ftb://instance/start/0c1d".into() });
        assert_eq!(g.art.cover[0], ArtRef::File { path: logo });
    }
}
