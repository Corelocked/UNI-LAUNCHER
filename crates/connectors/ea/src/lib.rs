//! EA app connector.
//!
//! The EA app's own install database is encrypted, so installs are found from
//! the files every EA install carries instead:
//!
//! * Candidate folders: installed-apps entries whose uninstaller lives under
//!   `EAInstaller` (each points at its game folder), plus every subfolder of
//!   the EA app's download locations (`user.downloadinplacedir` in
//!   `%LocalAppData%\Electronic Arts\EA Desktop\user_*.ini`, and the default
//!   `%ProgramFiles%\EA Games`).
//! * A folder is a game when it has `__Installer\installerdata.xml`, EA's
//!   install manifest: title, content ids and the launcher executable.
//! * Launch: the game's executable. EA games check in with the EA app
//!   themselves (and start it when needed), exactly as when started from a
//!   desktop shortcut.

use quick_xml::XmlVersion;
use quick_xml::events::Event;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::util::split_command_line;
use ugl_core::{DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct EaConnector {
    /// Override for the candidate game folders (tests).
    pub game_dirs: Option<Vec<PathBuf>>,
}

impl PlatformConnector for EaConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Ea
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Local,
            launch_granularity: LaunchGranularity::Game,
            uninstall: Support::Official,
        }
    }

    fn client_app(&self) -> Option<ClientApp> {
        client_exe().map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        // A game folder appearing or disappearing in a download location.
        library_dirs().into_iter().filter(|d| d.is_dir()).map(|d| WatchDir::new(d, &[])).collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let mut discovery =
            Discovery { client_found: self.game_dirs.is_some() || client_exe().is_some(), ..Default::default() };
        let (dirs, uninstallers) = match &self.game_dirs {
            Some(dirs) => (dirs.clone(), Vec::new()),
            None => candidate_dirs(),
        };
        let mut seen = BTreeSet::new();
        for dir in dirs {
            let manifest = dir.join("__Installer").join("installerdata.xml");
            let Ok(text) = std::fs::read_to_string(&manifest) else { continue };
            let key = dir.to_string_lossy().to_lowercase();
            if !seen.insert(key) {
                continue;
            }
            match parse_manifest(&text) {
                Some(m) => {
                    if let Some(mut game) = manifest_game(&dir, m) {
                        game.uninstall =
                            uninstallers.iter().find(|(d, _)| same_dir(d, &dir)).map(|(_, spec)| spec.clone());
                        discovery.games.push(game);
                    }
                }
                None => discovery.warnings.push(format!("{}: unrecognized install manifest", manifest.display())),
            }
        }
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(discovery)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Manifest {
    title: Option<String>,
    content_ids: Vec<String>,
    /// Launcher entries' `filePath`s, in file order (trials excluded).
    exe_paths: Vec<String>,
    parameters: Option<String>,
}

fn manifest_game(dir: &Path, m: Manifest) -> Option<DiscoveredGame> {
    let id = m.content_ids.first()?.clone();
    let title = m.title.or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))?;
    let exe = m.exe_paths.iter().map(|p| resolve_path(dir, p)).find(|p| p.is_file())?;
    let args = m.parameters.as_deref().map(split_command_line).unwrap_or_default();
    let mut game = DiscoveredGame::new(id, title, LaunchSpec::exec(exe, args));
    game.install_dir = Some(dir.to_path_buf());
    Some(game)
}

/// `[HKEY_LOCAL_MACHINE\SOFTWARE\...\Install Dir]bin\game.exe` → `<dir>\bin\game.exe`.
/// The bracketed registry value always names the install folder itself.
fn resolve_path(dir: &Path, raw: &str) -> PathBuf {
    let rel = raw.trim().rsplit_once(']').map_or(raw.trim(), |(_, rest)| rest);
    dir.join(rel.trim_start_matches(['\\', '/']))
}

/// Reads both manifest generations: `<DiPManifest>` (gameTitles/gameTitle)
/// and the older `<game>` (metadata/localeInfo/title). Prefers en_US titles.
fn parse_manifest(xml: &str) -> Option<Manifest> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut m = Manifest::default();
    let mut path: Vec<String> = Vec::new();
    let mut english = false;
    let mut title_is_english = false;
    let mut trial = false;
    let mut launcher_path: Option<String> = None;
    let mut launcher_params: Option<String> = None;
    let mut root_ok = false;
    // Text of the innermost open element; entities arrive as separate events.
    let mut text = String::new();
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_string();
                if path.is_empty() {
                    root_ok = name == "DiPManifest" || name == "game";
                }
                let locale = e.try_get_attribute("locale").ok().flatten().map(|a| a.value.to_ascii_lowercase());
                match name.as_str() {
                    "gameTitle" | "localeInfo" => english = locale.as_deref() == Some("en_us"),
                    "launcher" => {
                        trial = false;
                        launcher_path = None;
                        launcher_params = None;
                    }
                    _ => {}
                }
                path.push(name);
                text.clear();
            }
            Event::Text(t) => text.push_str(&t.xml_content(XmlVersion::Implicit1_0)),
            Event::GeneralRef(r) => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    text.push(c);
                } else {
                    text.push_str(match r.as_ref() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    });
                }
            }
            Event::End(_) => {
                let value = std::mem::take(&mut text).trim().to_string();
                let tag = path.last().map(String::as_str);
                let parent = path.len().checked_sub(2).and_then(|i| path.get(i)).map(String::as_str);
                match (parent, tag) {
                    _ if value.is_empty() => {}
                    (Some("gameTitles"), Some("gameTitle")) | (Some("localeInfo"), Some("title")) => {
                        if m.title.is_none() || (english && !title_is_english) {
                            m.title = Some(value);
                            title_is_english = english;
                        }
                    }
                    (Some("contentIDs"), Some("contentID")) => m.content_ids.push(value),
                    (Some("launcher"), Some("filePath")) => launcher_path = Some(value),
                    (Some("launcher"), Some("parameters")) => launcher_params = Some(value),
                    (Some("launcher"), Some("trial")) => trial = value == "1" || value.eq_ignore_ascii_case("true"),
                    _ => {}
                }
                if path.pop().as_deref() == Some("launcher")
                    && !trial
                    && let Some(p) = launcher_path.take()
                {
                    if m.exe_paths.is_empty() {
                        m.parameters = launcher_params.take();
                    }
                    m.exe_paths.push(p);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    root_ok.then_some(m)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    norm(a) == norm(b)
}

/// Folders that may hold an EA game, plus uninstall commands by folder.
fn candidate_dirs() -> (Vec<PathBuf>, Vec<(PathBuf, LaunchSpec)>) {
    let mut dirs = Vec::new();
    let mut uninstallers = Vec::new();
    for entry in ugl_core::util::uninstall_entries() {
        let (Some(location), Some(cmd)) = (entry.install_location, entry.uninstall_string) else { continue };
        if !cmd.to_ascii_lowercase().contains("eainstaller") {
            continue;
        }
        let mut parts = split_command_line(&cmd);
        if !parts.is_empty() {
            let program = parts.remove(0);
            uninstallers.push((location.clone(), LaunchSpec::exec(program, parts)));
        }
        dirs.push(location);
    }
    for library in library_dirs() {
        for entry in std::fs::read_dir(&library).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                dirs.push(entry.path());
            }
        }
    }
    (dirs, uninstallers)
}

/// The EA app's download locations.
fn library_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let settings = PathBuf::from(local).join(r"Electronic Arts\EA Desktop");
        for entry in std::fs::read_dir(settings).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if !(name.starts_with("user_") && name.ends_with(".ini")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
            dirs.extend(text.lines().filter_map(|l| {
                let (k, v) = l.split_once('=')?;
                let v = v.trim().trim_end_matches(['\\', '/']);
                (k.trim().eq_ignore_ascii_case("user.downloadinplacedir") && !v.is_empty()).then(|| PathBuf::from(v))
            }));
        }
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        dirs.push(PathBuf::from(pf).join("EA Games"));
    }
    let mut seen = BTreeSet::new();
    dirs.retain(|d| seen.insert(d.to_string_lossy().to_lowercase()));
    dirs
}

#[cfg(windows)]
fn client_exe() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    // EADesktop.exe sits two folders above the legacy CLI the registry points at.
    let from_registry = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\WOW6432Node\Electronic Arts\EA Desktop")
        .and_then(|k| k.get_value::<String, _>("DesktopAppPath"))
        .ok()
        .map(PathBuf::from);
    let default = std::env::var_os("ProgramFiles")
        .map(|p| PathBuf::from(p).join(r"Electronic Arts\EA Desktop\EA Desktop\EADesktop.exe"));
    from_registry
        .into_iter()
        .chain(default)
        .find(|p| p.is_file())
        .or_else(|| ugl_core::util::protocol_handler_exe("origin2"))
        .or_else(|| ugl_core::util::protocol_handler_exe("link2ea"))
}

#[cfg(not(windows))]
fn client_exe() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIP: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DiPManifest version="4.0">
  <gameTitles>
    <gameTitle locale="de_DE">Die Sims 4</gameTitle>
    <gameTitle locale="en_US">The Sims&#8482; 4</gameTitle>
  </gameTitles>
  <contentIDs><contentID>1011653</contentID><contentID>1011652</contentID></contentIDs>
  <runtime>
    <launcher uid="trial"><filePath>[HKEY_LOCAL_MACHINE\SOFTWARE\Maxis\The Sims 4\Install Dir]Game\Bin\Trial.exe</filePath><trial>1</trial></launcher>
    <launcher uid="main"><filePath>[HKEY_LOCAL_MACHINE\SOFTWARE\Maxis\The Sims 4\Install Dir]Game\Bin\TS4_x64.exe</filePath><parameters>-noborder</parameters><trial>0</trial></launcher>
  </runtime>
</DiPManifest>"#;

    const LEGACY: &str = r#"<game manifestVersion="3.0">
  <metadata><localeInfo locale="en_US"><title>Battlefield 1</title></localeInfo></metadata>
  <contentIDs><contentID>1026023</contentID></contentIDs>
  <runtime><launcher><filePath>[HKEY_LOCAL_MACHINE\SOFTWARE\EA Games\Battlefield 1\Install Dir]bf1.exe</filePath></launcher></runtime>
</game>"#;

    #[test]
    fn parses_both_manifest_generations() {
        let dip = parse_manifest(DIP).unwrap();
        assert_eq!(dip.title.as_deref(), Some("The Sims™ 4"));
        assert_eq!(dip.content_ids, ["1011653", "1011652"]);
        assert_eq!(dip.exe_paths.len(), 1, "trial launcher skipped");
        assert_eq!(dip.parameters.as_deref(), Some("-noborder"));

        let legacy = parse_manifest(LEGACY).unwrap();
        assert_eq!(legacy.title.as_deref(), Some("Battlefield 1"));
        assert_eq!(legacy.content_ids, ["1026023"]);

        assert!(parse_manifest("<other/>").is_none());
    }

    #[test]
    fn discovers_a_game_folder() {
        let root = std::env::temp_dir().join(format!("ugl-ea-test-{}", std::process::id()));
        let game_dir = root.join("The Sims 4");
        std::fs::create_dir_all(game_dir.join(r"__Installer")).unwrap();
        std::fs::create_dir_all(game_dir.join(r"Game\Bin")).unwrap();
        std::fs::write(game_dir.join(r"__Installer\installerdata.xml"), DIP).unwrap();
        std::fs::write(game_dir.join(r"Game\Bin\TS4_x64.exe"), b"").unwrap();
        std::fs::create_dir_all(root.join("Not a game")).unwrap();

        let connector = EaConnector { game_dirs: Some(vec![game_dir.clone(), root.join("Not a game"), game_dir]) };
        let found = connector.discover_installed().unwrap();
        std::fs::remove_dir_all(&root).ok();

        assert_eq!(found.games.len(), 1);
        let g = &found.games[0];
        assert_eq!(g.platform_game_id, "1011653");
        let LaunchSpec::Exec { program, args, .. } = &g.launch else { panic!() };
        assert!(program.ends_with(r"Game\Bin\TS4_x64.exe"));
        assert_eq!(args, &["-noborder"]);
    }
}
