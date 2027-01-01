//! ATLauncher. Keeps everything beside its executable (the installer uses
//! `%APPDATA%\ATLauncher`): `instances/<folder>/instance.json` per instance.

use crate::{Instance, capabilities, env_dir, find_exe, folder_name, https_image, local_image, subfolders};
use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct AtlauncherConnector {
    /// Override for the executable (tests).
    pub exe: Option<PathBuf>,
}

impl AtlauncherConnector {
    fn exe(&self) -> Option<PathBuf> {
        self.exe.clone().or_else(|| {
            let known = [env_dir("APPDATA", "ATLauncher"), env_dir("LOCALAPPDATA", "ATLauncher")];
            find_exe("ATLauncher.exe", "ATLauncher", known)
        })
    }
}

impl PlatformConnector for AtlauncherConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Atlauncher
    }

    fn capabilities(&self) -> Capabilities {
        capabilities(Support::Official, LaunchGranularity::Game)
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.exe().map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        let dir = self.exe().and_then(|e| Some(e.parent()?.join("instances"))).filter(|d| d.is_dir());
        dir.map(|d| WatchDir::new(d, &[])).into_iter().collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(exe) = self.exe() else { return Ok(Discovery::default()) };
        let mut discovery = Discovery { client_found: true, ..Default::default() };
        let Some(base) = exe.parent() else { return Ok(discovery) };
        for dir in subfolders(&base.join("instances")) {
            let manifest = dir.join("instance.json");
            let Ok(text) = std::fs::read_to_string(&manifest) else { continue };
            match parse(&text, &dir, base) {
                Ok(instance) => {
                    let launch = LaunchSpec::Exec {
                        program: exe.clone(),
                        args: vec!["--launch".into(), instance.name.clone()],
                        // ATLauncher looks for its data in the working directory.
                        cwd: Some(base.to_path_buf()),
                    };
                    discovery.games.push(instance.into_game(launch));
                }
                Err(e) => discovery.warnings.push(format!("{}: {e}", manifest.display())),
            }
        }
        Ok(discovery)
    }
}

/// A Mojang version file with ATLauncher's own data under `launcher`.
#[derive(Deserialize)]
struct Manifest {
    /// Minecraft version.
    id: Option<String>,
    launcher: Launcher,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Launcher {
    name: String,
    pack: Option<String>,
    loader_version: Option<Value>,
    /// Unix milliseconds.
    last_played: Option<Value>,
    // Only the image links are read from these large objects.
    curse_forge_project: Option<Value>,
    modrinth_project: Option<Value>,
}

fn parse(text: &str, dir: &Path, base: &Path) -> std::result::Result<Instance, String> {
    let Manifest { id: mc_version, launcher } = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let link = |project: &Option<Value>, pointer: &str| {
        https_image(project.as_ref().and_then(|p| p.pointer(pointer)).and_then(Value::as_str))
    };
    // Same order as ATLauncher: the user's image, then the pack's.
    let pack_image = launcher.pack.as_deref().map(safe_name).filter(|n| !n.is_empty()).and_then(|name| {
        local_image(base.join("configs").join("images").join(format!("{}.png", name.to_ascii_lowercase())))
    });
    let art: Vec<_> = local_image(dir.join("instance.png"))
        .into_iter()
        .chain(pack_image)
        .chain(link(&launcher.curse_forge_project, "/logo/url"))
        .chain(link(&launcher.curse_forge_project, "/logo/thumbnailUrl"))
        .chain(link(&launcher.modrinth_project, "/icon_url"))
        .collect();
    Ok(Instance {
        id: folder_name(dir),
        name: launcher.name,
        mc_version,
        loader: launcher.loader_version.as_ref().and_then(|l| l.get("type")?.as_str().map(str::to_string)),
        game_dir: dir.to_path_buf(),
        cover: art.clone(),
        hero: art,
        last_played: launcher.last_played.and_then(|v| v.as_i64()).map(|ms| ms / 1000),
        playtime_secs: None,
    })
}

/// How ATLauncher turns a pack name into an image file name.
fn safe_name(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{TempDir, version_art};
    use ugl_core::ArtRef;

    #[test]
    fn reads_instances() {
        let tmp = TempDir::new("atlauncher");
        let exe = tmp.write("ATLauncher.exe", "");
        tmp.write(
            "instances/SkyFactory4/instance.json",
            r#"{"id":"1.12.2","uuid":"x","launcher":{"name":"Sky Factory 4","pack":"Sky Factory!","lastPlayed":1790000000000,
                "loaderVersion":{"version":"14.23.5","type":"Forge"},
                "curseForgeProject":{"logo":{"url":"https://media.forgecdn.net/a.png"}}}}"#,
        );
        tmp.write("instances/Vanilla/instance.json", r#"{"id":"1.21.1","launcher":{"name":"Vanilla"}}"#);
        tmp.write("instances/Broken/instance.json", "{");
        let pack = tmp.write("configs/images/skyfactory.png", "");

        let found = AtlauncherConnector { exe: Some(exe.clone()) }.discover_installed().unwrap();
        assert_eq!((found.games.len(), found.warnings.len()), (2, 1));
        let g = &found.games[0];
        assert_eq!(g.subtitle.as_deref(), Some("Minecraft 1.12.2 · Forge"));
        assert_eq!(g.last_played, Some(1790000000));
        assert_eq!(
            g.launch,
            LaunchSpec::Exec {
                program: exe,
                args: vec!["--launch".into(), "Sky Factory 4".into()],
                cwd: Some(tmp.0.clone())
            }
        );
        let remote = ArtRef::Url { url: "https://media.forgecdn.net/a.png".into() };
        assert_eq!(g.art.cover[..2], [ArtRef::File { path: pack }, remote]);
        assert!(found.games[1].art.hero.contains(&version_art("1.21.1")));
    }
}
