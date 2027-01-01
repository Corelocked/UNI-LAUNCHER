//! Third-party Minecraft launchers. Each one keeps its modpacks as separate
//! instances on disk, and every instance becomes its own library entry with the
//! modpack's own art (the Minecraft version's art is only the fallback).
//!
//! | Launcher | Instances | Launch |
//! |---|---|---|
//! | Modrinth App | `app.db` (SQLite) | the instance, by deep link |
//! | Prism Launcher, MultiMC | `instances/*/instance.cfg` | the instance, `--launch` |
//! | ATLauncher | `instances/*/instance.json` | the instance, `--launch` |
//! | GDLauncher | `data/instances/*/instance.json` | opens the launcher |
//! | FTB App | `instances/*/instance.json` | the instance, by deep link |
//! | Technic | `installedPacks` | opens the launcher |
//!
//! Formats follow each launcher's published source code. Everything is read
//! only, and account files are never opened.

mod atlauncher;
mod ftb;
mod gdlauncher;
mod modrinth;
mod prism;
mod technic;

pub use atlauncher::AtlauncherConnector;
pub use ftb::FtbConnector;
pub use gdlauncher::GdlauncherConnector;
pub use modrinth::ModrinthConnector;
pub use prism::{MultimcConnector, PrismConnector};
pub use technic::TechnicConnector;

use std::path::{Path, PathBuf};
use ugl_core::connector::{Capabilities, LaunchGranularity, Support};
use ugl_core::{ArtRef, DiscoveredGame, LaunchSpec};

/// What every launcher knows about one instance.
#[derive(Debug, Default)]
struct Instance {
    id: String,
    name: String,
    mc_version: Option<String>,
    /// Loader in the launcher's own spelling (see [`loader_name`]).
    loader: Option<String>,
    /// The folder the game runs in (`--gameDir`).
    game_dir: PathBuf,
    /// The modpack's own images, best first.
    cover: Vec<ArtRef>,
    hero: Vec<ArtRef>,
    /// Unix seconds.
    last_played: Option<i64>,
    playtime_secs: Option<i64>,
}

impl Instance {
    fn into_game(self, launch: LaunchSpec) -> DiscoveredGame {
        let mut game = DiscoveredGame::new(self.id, self.name, launch);
        // Pack names are arbitrary; never merge them with other games.
        game.group_by_title = false;
        let mut subtitle = format!("Minecraft {}", self.mc_version.as_deref().unwrap_or("?"));
        if let Some(loader) = self.loader.as_deref().and_then(loader_name) {
            subtitle.push_str(" · ");
            subtitle.push_str(loader);
        }
        game.subtitle = Some(subtitle);
        game.process.jvm_game_dirs.push(self.game_dir.clone());
        game.install_dir = Some(self.game_dir).filter(|d| d.is_dir());
        game.last_played = self.last_played.filter(|&t| t > 0);
        game.playtime_secs = self.playtime_secs.filter(|&s| s > 0);
        game.art = ugl_oneclient::instance_art(self.mc_version, self.cover, self.hero);
        game
    }
}

/// Display name for a loader id such as `neoforge`, `net.minecraftforge` or
/// `1.20.1-forge-47.2.0`; `None` for vanilla.
fn loader_name(raw: &str) -> Option<&'static str> {
    let raw = raw.to_ascii_lowercase();
    [("neoforge", "NeoForge"), ("forge", "Forge"), ("fabric", "Fabric"), ("quilt", "Quilt")]
        .into_iter()
        .find(|(id, _)| raw.contains(id))
        .map(|(_, name)| name)
}

const fn capabilities(launch: Support, launch_granularity: LaunchGranularity) -> Capabilities {
    Capabilities { installed_detection: Support::Local, launch, launch_granularity, uninstall: Support::None }
}

/// A local image, only when it exists: art is fetched again once it appears.
fn local_image(path: PathBuf) -> Option<ArtRef> {
    path.is_file().then_some(ArtRef::File { path })
}

fn https_image(url: Option<&str>) -> Option<ArtRef> {
    url.filter(|u| u.starts_with("https://")).map(|u| ArtRef::Url { url: u.to_string() })
}

/// Folders directly inside `dir`, in a stable order.
fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    out.sort();
    out
}

fn folder_name(dir: &Path) -> String {
    dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The path in environment variable `name`, joined with `rest`.
fn env_dir(name: &str, rest: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(|p| PathBuf::from(p).join(rest))
}

/// Find a launcher's executable: known places first, then Windows' list of
/// installed apps. Link schemes are not trusted here, because these launchers
/// register each other's (`modrinth://`, `curseforge://`).
fn find_exe(exe_name: &str, app_name: &str, known: impl IntoIterator<Item = Option<PathBuf>>) -> Option<PathBuf> {
    if let Some(exe) = known.into_iter().flatten().map(|d| d.join(exe_name)).find(|p| p.is_file()) {
        return Some(exe);
    }
    ugl_core::util::uninstall_entries()
        .into_iter()
        .filter(|e| e.display_name.as_deref().is_some_and(|n| n.starts_with(app_name)))
        .find_map(|e| {
            // Some installers only record the icon, which sits in the same folder.
            let icon =
                e.display_icon.as_deref().map(|i| i.rsplit_once(',').map_or(i, |(path, _)| path).trim_matches('"'));
            let icon_dir = icon.and_then(|i| Path::new(i).parent().map(Path::to_path_buf));
            e.install_location.into_iter().chain(icon_dir).map(|d| d.join(exe_name)).find(|p| p.is_file())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder for one test, removed again when dropped.
    pub(crate) struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ugl-mc-{name} {}", std::process::id()));
            std::fs::remove_dir_all(&dir).ok();
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        pub fn write(&self, rel: &str, content: impl AsRef<[u8]>) -> PathBuf {
            let path = rel.split('/').fold(self.0.clone(), |p, part| p.join(part));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, content).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    pub(crate) fn version_art(version: &str) -> ArtRef {
        ArtRef::MinecraftVersion { version: Some(version.into()) }
    }

    #[test]
    fn names_loaders() {
        assert_eq!(loader_name("net.neoforged.NeoForge"), Some("NeoForge"));
        assert_eq!(loader_name("1.20.1-forge-47.2.0"), Some("Forge"));
        assert_eq!(loader_name("LegacyFabric"), Some("Fabric"));
        assert_eq!(loader_name("vanilla"), None);
    }
}
