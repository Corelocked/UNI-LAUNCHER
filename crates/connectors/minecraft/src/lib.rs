//! Minecraft connector (official Mojang/Microsoft launchers only).
//!
//! * **Java Edition**: the official launcher, either the Microsoft Store/GDK
//!   package or the legacy `MinecraftLauncher.exe`. Profile names and last-use
//!   times come from `.minecraft/launcher_profiles.json`. The official launcher
//!   has no supported command to start a specific profile, so launching opens it.
//! * **Bedrock** ("Minecraft for Windows"): the packaged app, activated by AUMID.
//!
//! Third-party launchers have their own connectors (CurseForge, OneClient,
//! Modrinth App, Prism Launcher and more).

use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use ugl_core::connector::{Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, LaunchSpec, PlatformId, Result};

const JAVA_LAUNCHER_FAMILY: &str = "Microsoft.4297127D64EC6_8wekyb3d8bbwe";
const BEDROCK_FAMILY: &str = "Microsoft.MinecraftUWP_8wekyb3d8bbwe";

#[derive(Debug, Default)]
pub struct MinecraftConnector {
    pub dot_minecraft: Option<PathBuf>,
}

impl PlatformConnector for MinecraftConnector {
    fn client_app(&self) -> Option<ClientApp> {
        match java_launcher()? {
            LaunchSpec::PackagedApp { aumid } => Some(ClientApp::Packaged { aumid }),
            _ => legacy_launcher_paths().into_iter().find(|p| p.is_file()).map(ClientApp::Exe),
        }
    }

    fn id(&self) -> PlatformId {
        PlatformId::Minecraft
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Official,
            launch_granularity: LaunchGranularity::ClientOnly,
            uninstall: Support::None,
        }
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let mut discovery = Discovery::default();
        let dot_minecraft = self.dot_minecraft.clone().or_else(default_dot_minecraft);

        if let Some(launch) = java_launcher() {
            discovery.client_found = true;
            let mut game = DiscoveredGame::new("java", "Minecraft: Java Edition", launch);
            game.art = latest_update_art();
            if let Some(dir) = dot_minecraft.filter(|d| d.is_dir()) {
                match read_profiles(&dir.join("launcher_profiles.json")) {
                    Ok(summary) => {
                        game.subtitle = Some(match summary.custom_profiles {
                            0 => "Official launcher".to_string(),
                            1 => "Official launcher · 1 custom profile".to_string(),
                            n => format!("Official launcher · {n} custom profiles"),
                        });
                        game.last_played = summary.last_used;
                        game.process.jvm_game_dirs.extend(summary.game_dirs);
                    }
                    Err(e) => discovery.warnings.push(format!("launcher_profiles.json: {e}")),
                }
                game.process.jvm_game_dirs.push(dir.clone());
                game.install_dir = Some(dir);
            }
            // The game runs in a JVM: recognize it by --gameDir, and claim any
            // other Minecraft JVM no more specific launcher (CurseForge, OneClient) owns.
            game.process.jvm_fallback = true;
            discovery.games.push(game);
        }

        if let Some(pkg) = ugl_xbox::find_package(BEDROCK_FAMILY) {
            discovery.client_found = true;
            let mut game =
                DiscoveredGame::new("bedrock", "Minecraft for Windows", LaunchSpec::PackagedApp { aumid: pkg.aumid });
            game.subtitle = Some("Bedrock Edition".into());
            game.art = latest_update_art();
            game.install_dir = Some(pkg.install_dir);
            discovery.games.push(game);
        }
        Ok(discovery)
    }
}

/// Both editions get the latest Minecraft update's key art: OneClient's
/// full-size copy when it is installed, else Mojang's own images.
fn latest_update_art() -> ArtHints {
    let cached = ugl_oneclient::cached_version_art(None).map(|path| ArtRef::File { path });
    let latest = ArtRef::MinecraftVersion { version: None };
    let sgdb = ArtRef::SteamGridDb { title: "Minecraft".into(), steam_appid: None };
    let slot = || cached.iter().cloned().chain([latest.clone(), sgdb.clone()]).collect::<Vec<_>>();
    ArtHints { cover: slot(), hero: slot(), logo: vec![sgdb.clone()] }
}

fn java_launcher() -> Option<LaunchSpec> {
    if let Some(pkg) = ugl_xbox::find_package(JAVA_LAUNCHER_FAMILY) {
        return Some(LaunchSpec::PackagedApp { aumid: pkg.aumid });
    }
    legacy_launcher_paths().into_iter().find(|p| p.is_file()).map(|p| LaunchSpec::exec(p, Vec::<String>::new()))
}

fn legacy_launcher_paths() -> Vec<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|p| PathBuf::from(p).join("Minecraft Launcher").join("MinecraftLauncher.exe"))
        .collect()
}

fn default_dot_minecraft() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join(".minecraft"))
    } else {
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".minecraft"))
    }
}

#[derive(Deserialize)]
struct ProfilesFile {
    #[serde(default)]
    profiles: HashMap<String, Profile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    #[serde(rename = "type")]
    kind: Option<String>,
    last_used: Option<String>,
    /// Custom profiles can run from their own game directory.
    game_dir: Option<String>,
}

#[derive(Debug, PartialEq)]
struct ProfileSummary {
    custom_profiles: usize,
    last_used: Option<i64>,
    game_dirs: Vec<PathBuf>,
}

fn read_profiles(path: &Path) -> std::result::Result<ProfileSummary, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    parse_profiles(&text)
}

fn parse_profiles(text: &str) -> std::result::Result<ProfileSummary, String> {
    let file: ProfilesFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let custom_profiles = file.profiles.values().filter(|p| p.kind.as_deref() == Some("custom")).count();
    let last_used = file
        .profiles
        .values()
        .filter_map(|p| p.last_used.as_deref())
        .filter_map(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
        .map(OffsetDateTime::unix_timestamp)
        // The launcher seeds built-in profiles with dates in 1970.
        .filter(|&t| t > 86_400 * 365)
        .max();
    let mut game_dirs: Vec<PathBuf> = file
        .profiles
        .values()
        .filter_map(|p| p.game_dir.as_deref())
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect();
    game_dirs.sort();
    game_dirs.dedup();
    Ok(ProfileSummary { custom_profiles, last_used, game_dirs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_profiles() {
        let json = r#"{"profiles":{
            "a":{"type":"latest-release","lastUsed":"1970-01-02T00:00:00.000Z"},
            "b":{"type":"custom","name":"Overhaul","lastUsed":"2026-01-30T01:39:44.702Z","gameDir":"D:\\mc\\overhaul"},
            "c":{"type":"custom","lastUsed":"garbage"}
        },"version":3}"#;
        let s = parse_profiles(json).unwrap();
        assert_eq!(s.custom_profiles, 2);
        assert_eq!(s.last_used, Some(1_769_737_184));
        assert_eq!(s.game_dirs, vec![PathBuf::from(r"D:\mc\overhaul")]);
    }
}
