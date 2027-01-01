//! Prism Launcher and MultiMC, which share one format: every folder in the
//! instances directory holds an `instance.cfg` (INI) with the name, icon and
//! playtime, and an `mmc-pack.json` listing Minecraft and the loader.

use crate::{Instance, capabilities, env_dir, find_exe, folder_name, local_image, subfolders};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{ArtRef, LaunchSpec, PlatformId, Result};

/// Icon formats the artwork cache can decode (the launchers also allow SVG).
const ICON_EXTENSIONS: [&str; 6] = ["png", "webp", "jpg", "jpeg", "gif", "ico"];

#[derive(Debug, Default)]
pub struct PrismConnector {
    /// Override for the data folder (tests).
    pub data_dir: Option<PathBuf>,
    /// Override for the executable (tests).
    pub exe: Option<PathBuf>,
}

impl PrismConnector {
    fn exe(&self) -> Option<PathBuf> {
        self.exe.clone().or_else(|| {
            let known = [
                install_dir_from_registry(),
                env_dir("LOCALAPPDATA", r"Programs\PrismLauncher"),
                env_dir("ProgramFiles", "PrismLauncher"),
                env_dir("USERPROFILE", r"scoop\apps\prismlauncher\current"),
            ];
            find_exe("prismlauncher.exe", "Prism Launcher", known)
        })
    }

    /// Portable copies keep their data beside the executable.
    fn data_dir(&self, exe: &Path) -> Option<PathBuf> {
        let portable = exe.parent().and_then(|root| {
            let user_data = root.join("UserData");
            if user_data.is_dir() {
                Some(user_data)
            } else {
                root.join("portable.txt").is_file().then(|| root.to_path_buf())
            }
        });
        self.data_dir
            .clone()
            .or_else(|| std::env::var_os("PRISMLAUNCHER_DATA_DIR").map(PathBuf::from))
            .or(portable)
            .or_else(|| env_dir("APPDATA", "PrismLauncher"))
            .filter(|d| d.is_dir())
    }

    fn layout(&self) -> Option<Layout> {
        let exe = self.exe()?;
        Some(Layout::read(self.data_dir(&exe)?, "prismlauncher.cfg"))
    }
}

impl PlatformConnector for PrismConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Prism
    }

    fn capabilities(&self) -> Capabilities {
        capabilities(Support::Official, LaunchGranularity::Game)
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.exe().map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        self.layout().map(|l| l.watch_dirs()).unwrap_or_default()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(exe) = self.exe() else { return Ok(Discovery::default()) };
        Ok(discover(&exe, self.layout()))
    }
}

/// MultiMC has no installer: it is unpacked anywhere and keeps its data beside
/// the executable, so only the usual places are checked.
#[derive(Debug, Default)]
pub struct MultimcConnector {
    /// Override for the executable (tests).
    pub exe: Option<PathBuf>,
}

impl MultimcConnector {
    fn exe(&self) -> Option<PathBuf> {
        self.exe.clone().or_else(|| {
            let user = ["MultiMC", r"Desktop\MultiMC", r"Downloads\MultiMC", r"Documents\MultiMC", r"Games\MultiMC"]
                .map(|p| env_dir("USERPROFILE", p));
            let local = ["MultiMC", r"Programs\MultiMC"].map(|p| env_dir("LOCALAPPDATA", p));
            let scoop = [env_dir("USERPROFILE", r"scoop\apps\multimc\current")];
            let drives = ('C'..='H')
                .flat_map(|d| ["MultiMC", r"Games\MultiMC"].map(|p| Some(PathBuf::from(format!(r"{d}:\{p}")))));
            find_exe("MultiMC.exe", "MultiMC", user.into_iter().chain(local).chain(scoop).chain(drives))
        })
    }

    fn layout(&self) -> Option<Layout> {
        Some(Layout::read(self.exe()?.parent()?.to_path_buf(), "multimc.cfg"))
    }
}

impl PlatformConnector for MultimcConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Multimc
    }

    fn capabilities(&self) -> Capabilities {
        capabilities(Support::Official, LaunchGranularity::Game)
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.exe().map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        self.layout().map(|l| l.watch_dirs()).unwrap_or_default()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(exe) = self.exe() else { return Ok(Discovery::default()) };
        Ok(discover(&exe, self.layout()))
    }
}

/// Where the launcher's settings say instances and icons are.
struct Layout {
    instance_dirs: Vec<PathBuf>,
    icons_dir: PathBuf,
}

impl Layout {
    fn read(data_dir: PathBuf, config: &str) -> Self {
        let cfg = read_ini(&data_dir.join(config)).unwrap_or_default();
        // Relative folders are relative to the data folder.
        let dir = |key: &str, default: &str| {
            data_dir.join(cfg.get(key).map(String::as_str).filter(|v| !v.is_empty()).unwrap_or(default))
        };
        let mut instance_dirs = vec![dir("InstanceDir", "instances")];
        let more: Vec<String> =
            cfg.get("AdditionalInstanceDirs").and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
        for extra in more.iter().filter(|d| !d.is_empty()).map(|d| data_dir.join(d)) {
            if !instance_dirs.contains(&extra) {
                instance_dirs.push(extra);
            }
        }
        Self { instance_dirs, icons_dir: dir("IconsDir", "icons") }
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        self.instance_dirs.iter().filter(|d| d.is_dir()).map(|d| WatchDir::new(d, &[])).collect()
    }
}

fn discover(exe: &Path, layout: Option<Layout>) -> Discovery {
    let mut discovery = Discovery { client_found: true, ..Default::default() };
    let Some(layout) = layout else { return discovery };
    for dir in layout.instance_dirs.iter().flat_map(|d| subfolders(d)) {
        let config = dir.join("instance.cfg");
        let id = folder_name(&dir);
        // The first folder with an id wins, as in the launcher.
        if !config.is_file() || discovery.games.iter().any(|g| g.platform_game_id == id) {
            continue;
        }
        let cfg = match read_ini(&config) {
            Ok(cfg) => cfg,
            Err(e) => {
                discovery.warnings.push(format!("{}: {e}", config.display()));
                continue;
            }
        };
        let launch = LaunchSpec::exec(exe, ["--launch".to_string(), id.clone()]);
        let mut game = read_instance(id, &dir, &cfg, &layout.icons_dir).into_game(launch);
        // The game gets its arguments over stdin, so the tracker recognizes it
        // by the instance's own natives folder instead of `--gameDir`.
        game.process.jvm_game_dirs.push(dir);
        discovery.games.push(game);
    }
    discovery
}

fn read_instance(id: String, dir: &Path, cfg: &HashMap<String, String>, icons_dir: &Path) -> Instance {
    let number = |key: &str| cfg.get(key).and_then(|v| v.parse::<i64>().ok());
    let pack = read_pack(&dir.join("mmc-pack.json"));
    let version_of = |uid: &str| pack.iter().find(|c| c.uid == uid).and_then(|c| c.version.clone());
    let loader = ["net.neoforged", "net.minecraftforge", "net.fabricmc.fabric-loader", "org.quiltmc.quilt-loader"]
        .into_iter()
        .find(|uid| pack.iter().any(|c| c.uid == *uid));
    // Same choice as the launcher: `.minecraft` only when `minecraft` is absent.
    let (plain, dotted) = (dir.join("minecraft"), dir.join(".minecraft"));
    let art: Vec<ArtRef> = cfg.get("iconKey").and_then(|key| find_icon(icons_dir, key)).into_iter().collect();
    Instance {
        name: cfg.get("name").filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| id.clone()),
        mc_version: version_of("net.minecraft").or_else(|| cfg.get("IntendedVersion").cloned()),
        loader: loader.map(|uid| if uid == "net.neoforged" { "neoforge" } else { uid }.to_string()),
        game_dir: if dotted.is_dir() && !plain.is_dir() { dotted } else { plain },
        cover: art.clone(),
        hero: art,
        last_played: number("lastLaunchTime").map(|ms| ms / 1000),
        playtime_secs: number("totalTimePlayed"),
        id,
    }
}

/// Modpack icons are files named after the key; the launchers' built-in icons
/// have no file and say nothing about the pack.
fn find_icon(icons_dir: &Path, key: &str) -> Option<ArtRef> {
    // A key is a plain name; never follow a path out of the icons folder.
    if key.is_empty() || key.contains(['/', '\\']) {
        return None;
    }
    let exact = Path::new(key)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| ICON_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .map(|_| icons_dir.join(key));
    exact.into_iter().chain(ICON_EXTENSIONS.map(|ext| icons_dir.join(format!("{key}.{ext}")))).find_map(local_image)
}

#[derive(Deserialize, Default)]
struct Pack {
    #[serde(default)]
    components: Vec<Component>,
}

#[derive(Deserialize)]
struct Component {
    uid: String,
    version: Option<String>,
}

fn read_pack(path: &Path) -> Vec<Component> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    serde_json::from_str::<Pack>(&text).unwrap_or_default().components
}

/// The launchers' INI flavor: `key=value` lines, values optionally quoted with
/// Qt's backslash escapes. Section names don't matter for the keys read here.
fn read_ini(path: &Path) -> std::result::Result<HashMap<String, String>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(parse_ini(&String::from_utf8_lossy(&bytes)))
}

fn parse_ini(text: &str) -> HashMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with(['#', ';', '[']))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), unescape(v.trim())))
        .collect()
}

fn unescape(raw: &str) -> String {
    let raw = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(raw);
    // Qt writes non-ASCII text as UTF-16 code units (`\xd83d\xde00`).
    let mut units: Vec<u16> = Vec::with_capacity(raw.len());
    let push = |units: &mut Vec<u16>, c: char| units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            push(&mut units, c);
            continue;
        }
        match chars.next() {
            Some('n') => push(&mut units, '\n'),
            Some('t') => push(&mut units, '\t'),
            Some('r') => push(&mut units, '\r'),
            Some('x') => {
                let mut code = 0u16;
                let mut digits = 0;
                while let Some(d) = chars.peek().and_then(|c| c.to_digit(16)).filter(|_| digits < 4) {
                    code = code * 16 + d as u16;
                    digits += 1;
                    chars.next();
                }
                units.push(code);
            }
            Some(other) => push(&mut units, other),
            None => push(&mut units, '\\'),
        }
    }
    String::from_utf16_lossy(&units)
}

/// `HKCU\Software\PrismLauncher` → `InstallDir`, written by the installer.
#[cfg(windows)]
fn install_dir_from_registry() -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let dir: String =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\PrismLauncher").ok()?.get_value("InstallDir").ok()?;
    Some(PathBuf::from(dir))
}

#[cfg(not(windows))]
fn install_dir_from_registry() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{TempDir, version_art};

    const PACK: &str = r#"{"components":[{"uid":"org.lwjgl3","version":"3.3.3"},
        {"uid":"net.minecraft","version":"1.20.1"},{"uid":"net.minecraftforge","version":"47.2.0"}],"formatVersion":1}"#;

    #[test]
    fn reads_prism_instances() {
        let tmp = TempDir::new("prism");
        let exe = tmp.write("app/prismlauncher.exe", "");
        tmp.write("data/prismlauncher.cfg", "[General]\nInstanceDir=packs\nIconsDir=icons\n");
        tmp.write(
            "data/packs/ATM9/instance.cfg",
            "[General]\nConfigVersion=1.3\nInstanceType=OneSix\niconKey=flame_atm9\nlastLaunchTime=1790000000000\nname=\"All the Mods 9: \\x2764\"\ntotalTimePlayed=7200\n",
        );
        tmp.write("data/packs/ATM9/mmc-pack.json", PACK);
        tmp.write("data/packs/ATM9/.minecraft/options.txt", "");
        tmp.write("data/packs/Plain/instance.cfg", "name=Plain\niconKey=default\n");
        tmp.write("data/packs/Plain/mmc-pack.json", PACK);
        tmp.write("data/packs/.tmp/readme.txt", "no instance.cfg");
        let icon = tmp.write("data/icons/flame_atm9.png", "");

        let connector = PrismConnector { data_dir: Some(tmp.0.join("data")), exe: Some(exe.clone()) };
        let packs = tmp.0.join("data").join("packs");
        assert_eq!(connector.watch_dirs(), [WatchDir::new(&packs, &[])]);
        let found = connector.discover_installed().unwrap();
        assert_eq!(found.games.len(), 2);
        let g = &found.games[0];
        assert_eq!(g.title, "All the Mods 9: ❤");
        assert_eq!(g.subtitle.as_deref(), Some("Minecraft 1.20.1 · Forge"));
        assert_eq!((g.last_played, g.playtime_secs), (Some(1790000000), Some(7200)));
        assert_eq!(g.launch, LaunchSpec::exec(&exe, ["--launch", "ATM9"]));
        assert_eq!(g.process.jvm_game_dirs, [packs.join("ATM9").join(".minecraft"), packs.join("ATM9")]);
        assert_eq!(g.art.cover[0], ArtRef::File { path: icon.clone() });
        assert_eq!(g.art.hero[0], ArtRef::File { path: icon });
        assert!(found.games[1].art.hero.contains(&version_art("1.20.1")), "built-in icons keep version art");
    }

    #[test]
    fn reads_multimc_beside_its_exe() {
        let tmp = TempDir::new("multimc");
        let exe = tmp.write("MultiMC.exe", "");
        tmp.write("instances/Pack/instance.cfg", "name=My Pack\n");
        tmp.write("instances/Pack/mmc-pack.json", PACK);
        let found = MultimcConnector { exe: Some(exe) }.discover_installed().unwrap();
        assert_eq!(found.games[0].title, "My Pack");
        assert_eq!(found.games[0].process.jvm_game_dirs[0], tmp.0.join("instances").join("Pack").join("minecraft"));
    }

    #[test]
    fn unescapes_qt_values() {
        assert_eq!(unescape(r#""a \"b\" \\ c""#), r#"a "b" \ c"#);
        assert_eq!(unescape(r"\xd83d\xde00!"), "😀!");
        assert_eq!(unescape("[\\\"D:/Packs\\\"]"), r#"["D:/Packs"]"#);
        assert_eq!(unescape("plain"), "plain");
    }

    #[test]
    fn icon_keys_cannot_leave_the_icons_folder() {
        let tmp = TempDir::new("icons");
        tmp.write("secret.png", "");
        std::fs::create_dir_all(tmp.0.join("icons")).unwrap();
        assert_eq!(find_icon(&tmp.0.join("icons"), "../secret"), None);
    }
}
