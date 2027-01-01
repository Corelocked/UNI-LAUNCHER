//! Steam connector.
//!
//! Installed games come from `libraryfolders.vdf` and each library's
//! `appmanifest_<appid>.acf`. Launching goes through the Steam client
//! (`steam.exe -applaunch <appid> [args]`), which keeps DRM, the overlay and
//! Steam Cloud working exactly as if the game were started from Steam.

pub mod account;
pub mod vdf;

use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, Error, LaunchSpec, PlatformId, Result, UpdateState, UpdateStatus};

/// App IDs that are installed like games but are runtimes or tools.
pub(crate) const NON_GAME_APPIDS: &[u32] = &[
    228980,  // Steamworks Common Redistributables
    1070560, // Steam Linux Runtime 1.0 (scout)
    1391110, // Steam Linux Runtime 2.0 (soldier)
    1628350, // Steam Linux Runtime 3.0 (sniper)
    1493710, // Proton Experimental
    2180100, // Proton Hotfix
    250820,  // SteamVR
    1007,    // Steamworks SDK Redist (legacy)
];

// AppState.StateFlags bits (from the Steam client's EAppState).
const FLAG_UNINSTALLED: u32 = 1;
const FLAG_UPDATE_REQUIRED: u32 = 2;
const FLAG_FULLY_INSTALLED: u32 = 4;
const FLAG_UPDATE_RUNNING: u32 = 256;
const FLAG_UPDATE_PAUSED: u32 = 512;
const FLAG_UPDATE_STARTED: u32 = 1024;
const FLAG_UNINSTALLING: u32 = 2048;

#[derive(Debug, Default)]
pub struct SteamConnector {
    /// Override for tests or portable installs; otherwise found via the registry.
    pub root: Option<PathBuf>,
}

impl PlatformConnector for SteamConnector {
    fn client_app(&self) -> Option<ClientApp> {
        ugl_core::util::protocol_handler_exe("steam")
            .or_else(|| find_steam_root().map(|r| r.join(if cfg!(windows) { "steam.exe" } else { "steam" })))
            .filter(|p| p.is_file())
            .map(ClientApp::Exe)
    }

    fn id(&self) -> PlatformId {
        PlatformId::Steam
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Official,
            launch_granularity: LaunchGranularity::Game,
            uninstall: Support::Official,
        }
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        let Some(root) = self.root.clone().or_else(find_steam_root) else {
            return Vec::new();
        };
        // appmanifest_*.acf per library; libraryfolders.vdf when libraries change.
        library_paths(&root, &mut Vec::new())
            .into_iter()
            .map(|l| WatchDir::new(l.join("steamapps"), &["acf", "vdf"]))
            .collect()
    }

    fn update_progress(&self, platform_game_id: &str, install_dir: &Path) -> Result<Option<UpdateState>> {
        // <library>/steamapps/common/<game> → <library>/steamapps
        let steamapps = install_dir
            .parent()
            .and_then(Path::parent)
            .filter(|_| !platform_game_id.is_empty() && platform_game_id.bytes().all(|b| b.is_ascii_digit()));
        let steamapps = steamapps.ok_or_else(|| Error::NotFound(format!("Steam app {platform_game_id}")))?;
        let path = steamapps.join(format!("appmanifest_{platform_game_id}.acf"));
        let text = std::fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?;
        // Steam may be halfway through writing it; the next poll gets it whole.
        let doc = vdf::parse(&text).map_err(|e| Error::parse("Steam manifest", e))?;
        let app = doc.get("AppState").ok_or_else(|| Error::parse("Steam manifest", "missing AppState"))?;
        Ok(manifest_update(app))
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(root) = self.root.clone().or_else(find_steam_root) else {
            return Ok(Discovery::default());
        };
        let mut discovery = Discovery { client_found: true, ..Default::default() };
        let steam_exe = root.join(if cfg!(windows) { "steam.exe" } else { "steam" });

        for library in library_paths(&root, &mut discovery.warnings) {
            let steamapps = library.join("steamapps");
            let Ok(entries) = std::fs::read_dir(&steamapps) else {
                discovery.warnings.push(format!("library folder not readable: {}", steamapps.display()));
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                    continue;
                }
                match read_manifest(&entry.path(), &steamapps, &steam_exe, &root) {
                    Ok(Some(game)) => discovery.games.push(game),
                    Ok(None) => {}
                    Err(e) => discovery.warnings.push(format!("{}: {e}", entry.path().display())),
                }
            }
        }
        Ok(discovery)
    }
}

fn library_paths(root: &Path, warnings: &mut Vec<String>) -> Vec<PathBuf> {
    let file = root.join("steamapps").join("libraryfolders.vdf");
    let mut paths = vec![root.to_path_buf()];
    match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|s| vdf::parse(&s)) {
        Ok(doc) => {
            if let Some(folders) = doc.get("libraryfolders") {
                for (_, folder) in folders.entries() {
                    // Modern format: { "path" "..." }. Legacy format: "1" "D:\\Lib".
                    let path = match folder {
                        vdf::Vdf::Obj(_) => folder.str("path").map(PathBuf::from),
                        vdf::Vdf::Str(s) => Some(PathBuf::from(s)),
                    };
                    if let Some(p) = path.filter(|p| p.is_dir())
                        && !paths.iter().any(|known| same_dir(known, &p))
                    {
                        paths.push(p);
                    }
                }
            }
        }
        Err(e) => warnings.push(format!("{}: {e}", file.display())),
    }
    paths
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn read_manifest(
    path: &Path,
    steamapps: &Path,
    steam_exe: &Path,
    root: &Path,
) -> std::result::Result<Option<DiscoveredGame>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let doc = vdf::parse(&text)?;
    let app = doc.get("AppState").ok_or("missing AppState")?;
    let appid: u32 = app.str("appid").and_then(|s| s.parse().ok()).ok_or("missing appid")?;
    if NON_GAME_APPIDS.contains(&appid) {
        return Ok(None);
    }
    let name =
        app.str("name").filter(|n| !n.is_empty()).map(str::to_owned).unwrap_or_else(|| format!("Steam app {appid}"));
    if name.starts_with("Proton ") || name.starts_with("Steam Linux Runtime") {
        return Ok(None);
    }
    let flags: u32 = app.str("StateFlags").and_then(|s| s.parse().ok()).unwrap_or(0);
    let install_dir = app.str("installdir").map(|d| steamapps.join("common").join(d));
    let dir_exists = install_dir.as_deref().is_some_and(Path::is_dir);
    if !is_installed(flags, dir_exists) {
        return Ok(None);
    }

    let id = appid.to_string();
    let launch = if cfg!(windows) && steam_exe.is_file() {
        LaunchSpec::exec(steam_exe, ["-applaunch".to_string(), id.clone()])
    } else {
        LaunchSpec::Uri { uri: format!("steam://rungameid/{appid}") }
    };
    let mut game = DiscoveredGame::new(&id, name, launch);
    game.install_dir = install_dir.filter(|d| d.is_dir());
    game.uninstall = Some(LaunchSpec::Uri { uri: format!("steam://uninstall/{appid}") });
    game.install = Some(LaunchSpec::Uri { uri: format!("steam://install/{appid}") });
    game.art = art_hints(Some(root), appid);
    game.last_played = app.str("LastPlayed").and_then(|s| s.parse::<i64>().ok()).filter(|&t| t > 0);
    game.update = manifest_update(app);
    Ok(Some(game))
}

fn manifest_update(app: &vdf::Vdf) -> Option<UpdateState> {
    let number = |key: &str| app.str(key).and_then(|s| s.parse::<u64>().ok());
    let flags = number("StateFlags").and_then(|f| u32::try_from(f).ok()).unwrap_or(0);
    update_state(flags, number("BytesDownloaded"), number("BytesToDownload"))
}

/// Artwork origins for an app: Steam's local 2× cache first (offline, HD), then
/// the store's current 2× CDN assets, then local 1× cache as an offline fallback.
/// Identical for local scans and account syncs so the two never fight over a source's artwork.
pub(crate) fn art_hints(root: Option<&Path>, appid: u32) -> ArtHints {
    let mut hints = ArtHints::default();
    let cache = root.map(|r| r.join("appcache").join("librarycache").join(appid.to_string()));
    let slots = [
        ("library_600x900_2x.jpg", "library_600x900.jpg", &mut hints.cover),
        ("library_hero_2x.jpg", "library_hero.jpg", &mut hints.hero),
        ("logo_2x.png", "logo.png", &mut hints.logo),
    ];
    for (hi, lo, slot) in slots {
        if let Some(path) = cache.as_deref().and_then(|c| find_cached(c, hi)) {
            slot.push(ArtRef::File { path });
        }
        slot.push(ArtRef::SteamStore { appid });
        if let Some(path) = cache.as_deref().and_then(|c| find_cached(c, lo)) {
            slot.push(ArtRef::File { path });
        }
    }
    hints
}

/// Newer Steam clients keep some library images one level down in hashed folders.
fn find_cached(dir: &Path, file: &str) -> Option<PathBuf> {
    let direct = dir.join(file);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path().join(file)).find(|p| p.is_file())
}

/// Update state from the manifest's `StateFlags` (Steam's EAppState bits) and
/// download counters.
fn update_state(flags: u32, downloaded: Option<u64>, total: Option<u64>) -> Option<UpdateState> {
    let status = if flags & FLAG_UPDATE_PAUSED != 0 {
        UpdateStatus::Paused
    } else if flags & (FLAG_UPDATE_RUNNING | FLAG_UPDATE_STARTED) != 0 {
        UpdateStatus::Downloading
    } else if flags & FLAG_UPDATE_REQUIRED != 0 {
        UpdateStatus::Available
    } else {
        return None;
    };
    let total = total.filter(|&t| t > 0);
    Some(UpdateState { downloaded: total.and(downloaded), total, ..UpdateState::new(status) })
}

fn is_installed(flags: u32, dir_exists: bool) -> bool {
    if flags & (FLAG_UNINSTALLED | FLAG_UNINSTALLING) != 0 {
        return false;
    }
    let updating = FLAG_UPDATE_REQUIRED | FLAG_UPDATE_RUNNING | FLAG_UPDATE_PAUSED | FLAG_UPDATE_STARTED;
    flags & FLAG_FULLY_INSTALLED != 0 || (flags & updating != 0 && dir_exists)
}

#[cfg(windows)]
pub fn find_steam_root() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let user = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .and_then(|k| k.get_value::<String, _>("SteamPath"));
    let machine = || {
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(r"SOFTWARE\WOW6432Node\Valve\Steam")
            .and_then(|k| k.get_value::<String, _>("InstallPath"))
    };
    user.or_else(|_| machine()).ok().map(PathBuf::from).filter(|p| p.join("steamapps").is_dir())
}

#[cfg(not(windows))]
pub fn find_steam_root() -> Option<PathBuf> {
    let home = directories::BaseDirs::new()?.home_dir().to_path_buf();
    [
        home.join(".steam/steam"),
        home.join(".local/share/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        home.join("Library/Application Support/Steam"),
    ]
    .into_iter()
    .find(|p| p.join("steamapps").is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_state_flags() {
        assert!(is_installed(4, true));
        assert!(is_installed(1026, true), "update in progress, files present");
        assert!(!is_installed(1026, false));
        assert!(!is_installed(4 | FLAG_UNINSTALLING, true));
        assert!(!is_installed(0, true));
    }

    #[test]
    fn update_states() {
        assert_eq!(update_state(4, Some(0), Some(0)), None);
        let queued = update_state(6, Some(0), Some(2_000)).unwrap();
        assert_eq!(queued.status, UpdateStatus::Available);
        let running = update_state(4 | 1024 | 256, Some(500), Some(2_000)).unwrap();
        assert_eq!(
            (running.status, running.downloaded, running.total),
            (UpdateStatus::Downloading, Some(500), Some(2_000))
        );
        assert_eq!(update_state(4 | 2 | 512, None, None).unwrap().status, UpdateStatus::Paused);
        assert_eq!(update_state(6, Some(9), Some(0)).unwrap().downloaded, None, "no total, no progress");
    }

    #[test]
    fn scans_a_fake_library() {
        let root = std::env::temp_dir().join(format!("ugl-steam-test-{}", std::process::id()));
        let apps = root.join("steamapps");
        std::fs::create_dir_all(apps.join("common/Portal")).unwrap();
        std::fs::write(apps.join("libraryfolders.vdf"), "\"libraryfolders\" {}").unwrap();
        std::fs::write(
            apps.join("appmanifest_400.acf"),
            "\"AppState\" { \"appid\" \"400\" \"name\" \"Portal\" \"StateFlags\" \"4\" \"installdir\" \"Portal\" \"LastPlayed\" \"1700000000\" }",
        )
        .unwrap();
        std::fs::write(
            apps.join("appmanifest_228980.acf"),
            "\"AppState\" { \"appid\" \"228980\" \"name\" \"Steamworks Common Redistributables\" \"StateFlags\" \"4\" }",
        )
        .unwrap();

        let found = SteamConnector { root: Some(root.clone()) }.discover_installed().unwrap();
        std::fs::remove_dir_all(&root).ok();
        assert!(found.client_found);
        assert_eq!(found.games.len(), 1);
        assert_eq!(found.games[0].title, "Portal");
        assert_eq!(found.games[0].last_played, Some(1_700_000_000));
    }
}
