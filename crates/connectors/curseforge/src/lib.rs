//! CurseForge connector.
//!
//! Lists Minecraft instances from `~/curseforge/minecraft/Instances/*/minecraftinstance.json`.
//! CurseForge exposes no supported way to start a specific instance from
//! outside the app, so launching opens CurseForge itself (via its registered
//! `curseforge://` protocol), where the instance is one click away.
//!
//! Known gap: a custom instances folder set inside the CurseForge app is not
//! read yet (it lives in the app's internal storage); the default location is used.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct CurseForgeConnector {
    pub instances_dir: Option<PathBuf>,
}

impl PlatformConnector for CurseForgeConnector {
    fn client_app(&self) -> Option<ClientApp> {
        let exe = ugl_core::util::protocol_handler_exe("curseforge")?;
        // The Overwolf-hosted app: its exe carries Overwolf's icon, but the
        // package folder holds CurseForge's own.
        let own_icon = exe.parent().map(|d| d.join("icon.ico")).filter(|p| p.is_file());
        Some(own_icon.map_or(ClientApp::Exe(exe), ClientApp::IconFile))
    }

    fn id(&self) -> PlatformId {
        PlatformId::Curseforge
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::DeepLink,
            launch_granularity: LaunchGranularity::ClientOnly,
            uninstall: Support::None,
        }
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        // A modpack being added or removed creates or deletes its folder.
        self.instances_dir
            .clone()
            .or_else(default_instances_dir)
            .filter(|d| d.is_dir())
            .map(|d| WatchDir::new(d, &[]))
            .into_iter()
            .collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let instances = self.instances_dir.clone().or_else(default_instances_dir).filter(|d| d.is_dir());
        let mut discovery =
            Discovery { client_found: protocol_registered() || instances.is_some(), ..Default::default() };
        let Some(dir) = instances else {
            return Ok(discovery);
        };

        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let manifest = entry.path().join("minecraftinstance.json");
            if !manifest.is_file() {
                continue;
            }
            match read_instance(&manifest, &entry.path()) {
                Ok(game) => discovery.games.push(game),
                Err(e) => discovery.warnings.push(format!("{}: {e}", manifest.display())),
            }
        }
        Ok(discovery)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Instance {
    name: Option<String>,
    guid: Option<String>,
    game_version: Option<String>,
    last_played: Option<String>,
    base_mod_loader: Option<ModLoader>,
    /// User-chosen instance image.
    profile_image_path: Option<String>,
    installed_modpack: Option<Modpack>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Modpack {
    thumbnail_url: Option<String>,
}

#[derive(Deserialize)]
struct ModLoader {
    name: Option<String>,
}

fn read_instance(manifest: &Path, folder: &Path) -> std::result::Result<DiscoveredGame, String> {
    let text = std::fs::read_to_string(manifest).map_err(|e| e.to_string())?;
    parse_instance(&text, folder)
}

fn parse_instance(text: &str, folder: &Path) -> std::result::Result<DiscoveredGame, String> {
    let inst: Instance = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let folder_name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let id = inst.guid.filter(|g| !g.is_empty()).unwrap_or_else(|| folder_name.clone());
    let title = inst.name.filter(|n| !n.is_empty()).unwrap_or(folder_name);

    let mut game = DiscoveredGame::new(id, title, LaunchSpec::Uri { uri: "curseforge://".into() });
    game.group_by_title = false;
    game.install_dir = Some(folder.to_path_buf());
    // CurseForge runs the instance through the Minecraft launcher with the
    // instance folder as --gameDir; that is how the tracker tells packs apart.
    game.process.jvm_game_dirs.push(folder.to_path_buf());
    game.subtitle = Some(subtitle(inst.game_version.as_deref(), inst.base_mod_loader.and_then(|l| l.name).as_deref()));
    let mut art = minecraft_art(inst.game_version.clone());
    let mut cover = Vec::new();
    if let Some(p) = inst.profile_image_path.filter(|p| !p.is_empty()) {
        cover.push(ArtRef::File { path: PathBuf::from(p) });
    }
    if let Some(url) = inst.installed_modpack.and_then(|m| m.thumbnail_url).filter(|u| u.starts_with("https://")) {
        cover.push(ArtRef::Url { url });
    }
    cover.append(&mut art.cover);
    art.cover = cover;
    game.art = art;
    game.last_played = inst
        .last_played
        .and_then(|s| OffsetDateTime::parse(&s, &Rfc3339).ok())
        .map(OffsetDateTime::unix_timestamp)
        .filter(|&t| t > 0);
    Ok(game)
}

/// "Minecraft 1.21.1 · NeoForge" from a version and a loader id like "neoforge-21.1.244".
fn subtitle(version: Option<&str>, loader: Option<&str>) -> String {
    let mut s = format!("Minecraft {}", version.unwrap_or("?"));
    if let Some(kind) = loader.and_then(|l| l.split('-').next()).filter(|k| !k.is_empty()) {
        let pretty = match kind.to_ascii_lowercase().as_str() {
            "forge" => "Forge".to_string(),
            "neoforge" => "NeoForge".to_string(),
            "fabric" => "Fabric".to_string(),
            "quilt" => "Quilt".to_string(),
            other => other.to_string(),
        };
        s.push_str(" · ");
        s.push_str(&pretty);
    }
    s
}

/// Instance names are arbitrary, so title searches would match junk; use the
/// official key art of the instance's Minecraft version.
fn minecraft_art(version: Option<String>) -> ArtHints {
    // OneClient's full-size copy of the version's update art, when installed.
    let cached = ugl_oneclient::cached_version_art(version.as_deref()).map(|path| ArtRef::File { path });
    let version_art = ArtRef::MinecraftVersion { version };
    let sgdb = ArtRef::SteamGridDb { title: "Minecraft".into(), steam_appid: None };
    let slot = || cached.iter().cloned().chain([version_art.clone(), sgdb.clone()]).collect::<Vec<_>>();
    ArtHints { cover: slot(), hero: slot(), logo: vec![sgdb.clone()] }
}

fn default_instances_dir() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join("curseforge").join("minecraft").join("Instances"))
}

#[cfg(windows)]
fn protocol_registered() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CLASSES_ROOT;
    RegKey::predef(HKEY_CLASSES_ROOT).open_subkey(r"curseforge\shell\open\command").is_ok()
}

#[cfg(not(windows))]
fn protocol_registered() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_instance() {
        let json = r#"{"name":"Tensura Neo Otherworld","guid":"5227","gameVersion":"1.21.1",
            "lastPlayed":"2026-10-06T00:51:14.718Z","baseModLoader":{"name":"neoforge-21.1.244"}}"#;
        let g = parse_instance(json, Path::new("Instances/Tensura Neo Otherworld")).unwrap();
        assert_eq!(g.platform_game_id, "5227");
        assert_eq!(g.subtitle.as_deref(), Some("Minecraft 1.21.1 · NeoForge"));
        assert!(g.last_played.is_some());
        assert!(!g.group_by_title);
        assert!(matches!(g.art.cover.last(), Some(ArtRef::SteamGridDb { title, .. }) if title == "Minecraft"));
    }
}
