//! GDLauncher (Carbon). Instances are `<data>/instances/<folder>/instance.json`
//! with the game itself in the `instance` subfolder. GDLauncher has no command
//! or link to start one instance, so launching opens the app.

use crate::{Instance, capabilities, env_dir, find_exe, folder_name, local_image, subfolders};
use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct GdlauncherConnector {
    /// Override for `%APPDATA%\gdlauncher_carbon` (tests).
    pub user_data: Option<PathBuf>,
    /// Override for the executable (tests).
    pub exe: Option<PathBuf>,
}

impl GdlauncherConnector {
    fn exe(&self) -> Option<PathBuf> {
        self.exe.clone().or_else(|| {
            let handler = ugl_core::util::protocol_handler_exe("gdlauncher");
            let known = [
                handler.and_then(|exe| exe.parent().map(Path::to_path_buf)),
                env_dir("LOCALAPPDATA", r"Programs\GDLauncher"),
                env_dir("ProgramFiles", "GDLauncher"),
            ];
            find_exe("GDLauncher.exe", "GDLauncher", known)
        })
    }

    fn instances_dir(&self) -> Option<PathBuf> {
        let user_data = self.user_data.clone().or_else(|| env_dir("APPDATA", "gdlauncher_carbon"))?;
        // Written when the user moves the data folder.
        let moved = std::fs::read_to_string(user_data.join("runtime_path_override"))
            .ok()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_dir());
        Some(moved.unwrap_or_else(|| user_data.join("data")).join("instances")).filter(|d| d.is_dir())
    }
}

impl PlatformConnector for GdlauncherConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Gdlauncher
    }

    fn capabilities(&self) -> Capabilities {
        capabilities(Support::DeepLink, LaunchGranularity::ClientOnly)
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.exe().map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        self.instances_dir().map(|d| WatchDir::new(d, &[])).into_iter().collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(exe) = self.exe() else { return Ok(Discovery::default()) };
        let mut discovery = Discovery { client_found: true, ..Default::default() };
        for dir in self.instances_dir().iter().flat_map(|d| subfolders(d)) {
            let manifest = dir.join("instance.json");
            let Ok(text) = std::fs::read_to_string(&manifest) else { continue };
            match parse(&text, &dir) {
                Ok(i) => discovery.games.push(i.into_game(LaunchSpec::exec(&exe, [] as [&str; 0]))),
                Err(e) => discovery.warnings.push(format!("{}: {e}", manifest.display())),
            }
        }
        Ok(discovery)
    }
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    /// File name inside the instance folder.
    icon: Option<String>,
    last_played: Option<String>,
    #[serde(default)]
    seconds_played: i64,
    #[serde(default)]
    game_configuration: GameConfiguration,
}

#[derive(Deserialize, Default)]
struct GameConfiguration {
    /// `{release, modloaders: [{type}]}`, or the name of a custom version.
    version: Option<Value>,
}

fn parse(text: &str, dir: &Path) -> std::result::Result<Instance, String> {
    let m: Manifest = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let version = m.game_configuration.version;
    let text_at = |pointer: &str| version.as_ref()?.pointer(pointer)?.as_str().map(str::to_string);
    let art: Vec<_> = m.icon.filter(|i| !i.is_empty()).and_then(|i| local_image(dir.join(i))).into_iter().collect();
    Ok(Instance {
        id: folder_name(dir),
        name: m.name,
        mc_version: text_at("/release").or_else(|| text_at("")),
        loader: text_at("/modloaders/0/type"),
        game_dir: dir.join("instance"),
        cover: art.clone(),
        hero: art,
        last_played: m
            .last_played
            .and_then(|s| OffsetDateTime::parse(&s, &Rfc3339).ok())
            .map(OffsetDateTime::unix_timestamp),
        playtime_secs: Some(m.seconds_played),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::TempDir;
    use ugl_core::ArtRef;

    #[test]
    fn reads_instances_from_a_moved_data_folder() {
        let tmp = TempDir::new("gdlauncher");
        let exe = tmp.write("GDLauncher.exe", "");
        tmp.write("user/runtime_path_override", tmp.0.join("moved").to_string_lossy().as_bytes());
        tmp.write(
            "moved/instances/Full/instance.json",
            r#"{"_version":"1","name":"Full Pack","icon":"icon.png","last_played":"2024-03-04T05:06:07Z","seconds_played":3600,
                "modpack":{"platform":"Curseforge","project_id":123,"file_id":456,"locked":true},
                "game_configuration":{"version":{"release":"1.20.1","modloaders":[{"type":"Forge","version":"47.3.0"}]}}}"#,
        );
        tmp.write(
            "moved/instances/Custom/instance.json",
            r#"{"_version":"1","name":"Custom","icon":null,"last_played":null,"game_configuration":{"version":"my-version"}}"#,
        );
        let icon = tmp.write("moved/instances/Full/icon.png", "");

        let connector = GdlauncherConnector { user_data: Some(tmp.0.join("user")), exe: Some(exe) };
        let found = connector.discover_installed().unwrap();
        assert!(found.warnings.is_empty(), "{:?}", found.warnings);
        assert_eq!(found.games[0].subtitle.as_deref(), Some("Minecraft my-version"));
        let g = &found.games[1];
        assert_eq!((g.title.as_str(), g.subtitle.as_deref()), ("Full Pack", Some("Minecraft 1.20.1 · Forge")));
        assert_eq!((g.last_played, g.playtime_secs), (Some(1709528767), Some(3600)));
        assert!(g.process.jvm_game_dirs[0].ends_with("Full/instance"));
        assert_eq!(g.art.hero[0], ArtRef::File { path: icon });
    }
}
