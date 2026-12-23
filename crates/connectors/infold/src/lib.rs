//! Infold connector: Infinity Nikki from its standalone launchers, global
//! (Infold Games) and mainland China (无限暖暖 by Papergames, official and
//! Bilibili channels). Each launcher hosts only this one game.
//!
//! * Launcher: the installed-apps entry whose `DisplayName` is the launcher's
//!   name (`InfinityNikkiGlobal Launcher`, `InfinityNikki Launcher`,
//!   `InfinityNikkiBili Launcher`; per-user and both machine views), read from
//!   its `InstallLocation`, `DisplayIcon` or `UninstallString`, falling back to
//!   a folder of that name under `%SystemDrive%`, `%ProgramFiles%` and
//!   `%ProgramFiles(x86)%`. A folder only counts when `launcher.exe` is in it.
//! * Installs: `gameDir=` in `%LOCALAPPDATA%\<launcher name>\config.ini`
//!   (forward slashes; the game can live anywhere), then the default
//!   `<launcher>\InfinityNikkiGlobal`, `InfinityNikki` or `InfinityNikkiBili`.
//!   A game only counts when `InfinityNikki.exe` and the Shipping exe exist,
//!   and is rejected when its `product.db` (small JSON) names another
//!   channel's launcher. Only the `gameDir` line of `config.ini` is used: the
//!   same file holds the launcher's login token. Steam and Epic copies run the
//!   same launcher but are reported by those connectors, so folders under
//!   `steamapps` or Epic's `InfinityNikkiEpic*` folders are never used.
//! * Launch: `launcher.exe` with its folder as working directory; it hosts
//!   only this game, and the user presses Start. Neither game exe can be run
//!   directly (the game exits asking for its launcher). The one headless path,
//!   verified on China only, is `<launcher>\<newest x.y.z>\xstarter.exe
//!   -skiplauncher` with the launcher folder as working directory, but it must
//!   be started with the `runas` verb: omitting it fails even through the
//!   shell, which would elevate a manifest that demands it, so a plain spawn
//!   never hits core's UAC retry. Until core can request elevation (treating
//!   a cancelled UAC prompt, error 1223, as a no-op), every channel opens the
//!   launcher, hence client-only granularity.
//! * Uninstall: not offered. The launcher's uninstaller removes the launcher
//!   itself; whether it also removes the game is unverified.
//!
//! Tracking matches the game's exe names as well as paths: xstarter runs
//! elevated and Anti-Cheat Expert protects the game, so a non-elevated Uni
//! Launcher cannot read their paths. Every copy (each channel, Steam, Epic)
//! shares those names, so with several installed a session cannot be told
//! apart by copy; all of them are titled "Infinity Nikki" and group together.
//!
//! Read-only: never writes the launcher's files and never touches game files,
//! game memory or the anti-cheat.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::util::{UninstallEntry, first_command_token};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, LaunchSpec, PlatformId, Result};

const TITLE: &str = "Infinity Nikki";
const LAUNCHER_EXE: &str = "launcher.exe";
const BOOTSTRAP_EXE: &str = "InfinityNikki.exe";
const SHIPPING_EXE: &str = "X6Game-Win64-Shipping.exe";
const SHIPPING_DIR: &str = r"X6Game\Binaries\Win64";
/// Infinity Nikki on Steam, for official store artwork.
const STEAM_APPID: u32 = 3164330;
/// `product.db` names confirmed in the wild. The global launcher's own value
/// is unknown, so only these can prove a folder belongs to another channel.
const KNOWN_MARKERS: [&str; 3] =
    ["InfinityNikki Launcher", "InfinityNikkiBili Launcher", "InfinityNikkiSteam Launcher"];
/// `product.db` is tiny; anything bigger is not the file we know.
const MAX_PRODUCT_BYTES: u64 = 16 * 1024;
const MAX_CONFIG_BYTES: u64 = 64 * 1024;

#[derive(Debug, Default)]
pub struct InfoldConnector {
    /// Override for what is read from this PC (tests).
    pub machine: Option<Machine>,
}

/// The places on this PC that record an Infinity Nikki launcher.
#[derive(Debug, Clone, Default)]
pub struct Machine {
    /// Windows' installed-apps list.
    pub entries: Vec<UninstallEntry>,
    /// Folders a launcher may be installed into under its own name.
    pub base_dirs: Vec<PathBuf>,
    /// `%LOCALAPPDATA%`, holding each launcher's `config.ini`.
    pub local_app_data: Option<PathBuf>,
}

impl Machine {
    fn detect() -> Self {
        let env_dir = |key: &str| std::env::var_os(key).map(PathBuf::from);
        // `%SystemDrive%` is `C:`, which would join as a drive-relative path.
        let system_root =
            std::env::var("SystemDrive").ok().map(|d| PathBuf::from(format!(r"{}\", d.trim_end_matches('\\'))));
        Self {
            entries: ugl_core::util::uninstall_entries(),
            base_dirs: system_root
                .into_iter()
                .chain(env_dir("ProgramFiles"))
                .chain(env_dir("ProgramFiles(x86)"))
                .collect(),
            local_app_data: env_dir("LOCALAPPDATA"),
        }
    }

    fn data_dir(&self, channel: Channel) -> Option<PathBuf> {
        self.local_app_data.as_ref().map(|d| d.join(channel.launcher_name()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    Global,
    China,
    Bilibili,
}

impl Channel {
    const ALL: [Channel; 3] = [Channel::Global, Channel::China, Channel::Bilibili];

    /// Also the installed-apps `DisplayName`, the `%LOCALAPPDATA%` folder and the `product.db` name.
    fn launcher_name(self) -> &'static str {
        match self {
            Self::Global => "InfinityNikkiGlobal Launcher",
            Self::China => "InfinityNikki Launcher",
            Self::Bilibili => "InfinityNikkiBili Launcher",
        }
    }

    /// The game folder the launcher creates inside its own folder by default.
    fn game_folder(self) -> &'static str {
        match self {
            Self::Global => "InfinityNikkiGlobal",
            Self::China => "InfinityNikki",
            Self::Bilibili => "InfinityNikkiBili",
        }
    }

    fn game_id(self) -> &'static str {
        match self {
            Self::Global => "infinity-nikki-global",
            Self::China => "infinity-nikki-cn",
            Self::Bilibili => "infinity-nikki-cn-bilibili",
        }
    }

    fn subtitle(self) -> Option<&'static str> {
        match self {
            Self::Global => None,
            Self::China => Some("China"),
            Self::Bilibili => Some("China · bilibili"),
        }
    }
}

/// One channel's launcher found on disk.
struct Install {
    channel: Channel,
    /// Folders holding `launcher.exe`, most trustworthy first.
    roots: Vec<PathBuf>,
    /// `gameDir` from the launcher's `config.ini`, not yet checked on disk.
    config_game_dir: Option<PathBuf>,
}

impl PlatformConnector for InfoldConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Infold
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Local,
            launch_granularity: LaunchGranularity::ClientOnly,
            uninstall: Support::None,
        }
    }

    fn client_app(&self) -> Option<ClientApp> {
        installs(&self.machine()).first().map(|i| ClientApp::Exe(i.roots[0].join(LAUNCHER_EXE)))
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        let machine = self.machine();
        let mut dirs = Vec::new();
        for install in installs(&machine) {
            // Installing the game adds its folder here by default.
            dirs.extend(install.roots.iter().map(|r| WatchDir::new(r, &[])));
            if let Some(data) = machine.data_dir(install.channel).filter(|d| d.is_dir()) {
                dirs.push(WatchDir::new(data, &["ini"]));
            }
        }
        dirs
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let mut discovery = Discovery::default();
        let mut seen_dirs = HashSet::new();
        for install in installs(&self.machine()) {
            discovery.client_found = true;
            let channel = install.channel;
            let mut candidates: Vec<PathBuf> = install.config_game_dir.clone().into_iter().collect();
            candidates.extend(install.roots.iter().map(|r| r.join(channel.game_folder())));
            let mut checked = HashSet::new();
            let game_root = candidates.into_iter().find(|dir| {
                checked.insert(dir_key(dir))
                    && !is_store_copy(dir)
                    && is_game_root(dir)
                    && !foreign_marker(dir, channel, &mut discovery.warnings)
            });
            let Some(game_root) = game_root else { continue };
            if !seen_dirs.insert(dir_key(&game_root)) {
                continue;
            }
            // Launch through the launcher that owns the game folder, when one does.
            let root = install.roots.iter().find(|r| is_inside(&game_root, r)).unwrap_or(&install.roots[0]);
            discovery.games.push(game(channel, root, game_root));
        }
        Ok(discovery)
    }
}

impl InfoldConnector {
    fn machine(&self) -> Machine {
        self.machine.clone().unwrap_or_else(Machine::detect)
    }
}

/// Channels with a launcher on disk.
fn installs(machine: &Machine) -> Vec<Install> {
    Channel::ALL
        .into_iter()
        .filter_map(|channel| {
            let config_game_dir = machine.data_dir(channel).and_then(|d| read_game_dir(&d.join("config.ini")));
            let roots = launcher_roots(channel, machine, config_game_dir.as_deref());
            (!roots.is_empty()).then_some(Install { channel, roots, config_game_dir })
        })
        .collect()
}

/// Existing launcher folders for a channel, deduplicated, most trustworthy first.
fn launcher_roots(channel: Channel, machine: &Machine, config_game_dir: Option<&Path>) -> Vec<PathBuf> {
    let name = channel.launcher_name();
    let parent = |p: PathBuf| p.parent().map(Path::to_path_buf);
    let mut candidates = Vec::new();
    for entry in
        machine.entries.iter().filter(|e| e.display_name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name)))
    {
        candidates.extend(entry.install_location.clone());
        candidates.extend(entry.display_icon.as_deref().and_then(icon_path).and_then(parent));
        candidates.extend(
            entry.uninstall_string.as_deref().and_then(first_command_token).map(PathBuf::from).and_then(parent),
        );
    }
    // The default game folder sits inside the launcher folder.
    candidates.extend(config_game_dir.and_then(Path::parent).map(Path::to_path_buf));
    candidates.extend(machine.base_dirs.iter().map(|b| b.join(name)));
    let mut seen = HashSet::new();
    candidates
        .into_iter()
        .filter(|r| r.is_absolute() && !is_store_copy(r) && r.join(LAUNCHER_EXE).is_file() && seen.insert(dir_key(r)))
        .collect()
}

/// Steam and Epic copies ship the same launcher layout (and a `gameDir` can
/// point into them); those connectors report them.
fn is_store_copy(path: &Path) -> bool {
    path.components().any(|c| {
        let part = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        part == "steamapps" || part.starts_with("infinitynikkiepic")
    })
}

/// The file in a `DisplayIcon` value (`"C:\x\launcher.exe",0`).
fn icon_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    let file = match raw.rsplit_once(',') {
        Some((file, index)) if index.trim().parse::<i32>().is_ok() => file,
        _ => raw,
    };
    let file = file.trim().trim_matches('"');
    (!file.is_empty()).then(|| PathBuf::from(file))
}

/// `gameDir` from a launcher `config.ini`. Every other line is ignored unread:
/// the file also stores the launcher's login token.
fn read_game_dir(config: &Path) -> Option<PathBuf> {
    let mut bytes = Vec::new();
    File::open(config).ok()?.take(MAX_CONFIG_BYTES).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let value = text.lines().find_map(game_dir_value)?;
    clean_path(value).filter(|p| p.is_absolute())
}

/// The value of a `gameDir = ...` line, up to an inline `;`/`#` comment.
fn game_dir_value(line: &str) -> Option<&str> {
    let (key, value) = line.split_once('=')?;
    if !key.trim().trim_start_matches('\u{feff}').eq_ignore_ascii_case("gameDir") {
        return None;
    }
    let value = value.split([';', '#']).next().unwrap_or_default().trim();
    (!value.is_empty()).then_some(value)
}

/// The launcher writes paths with forward slashes (`E:/InfinityNikki Launcher/InfinityNikki`).
fn clean_path(raw: &str) -> Option<PathBuf> {
    let path = raw.trim().trim_matches('"').trim().replace('/', "\\");
    let trimmed = path.trim_end_matches('\\');
    if trimmed.is_empty() {
        return None;
    }
    // Keep the separator of a drive root ("E:\").
    Some(PathBuf::from(if trimmed.ends_with(':') { format!(r"{trimmed}\") } else { trimmed.to_string() }))
}

fn is_game_root(dir: &Path) -> bool {
    dir.join(BOOTSTRAP_EXE).is_file() && dir.join(SHIPPING_DIR).join(SHIPPING_EXE).is_file()
}

/// Whether the folder's `product.db` says another channel installed it. A
/// missing or unreadable file is no evidence either way.
fn foreign_marker(game_root: &Path, channel: Channel, warnings: &mut Vec<String>) -> bool {
    let path = game_root.join("product.db");
    let Ok(meta) = std::fs::metadata(&path) else { return false };
    let name = (meta.len() <= MAX_PRODUCT_BYTES)
        .then(|| std::fs::read(&path).ok())
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|json| json.get("name")?.as_str().map(|s| s.trim().to_string()));
    let Some(name) = name else {
        warnings.push(format!("{}: unrecognized format", path.display()));
        return false;
    };
    !name.eq_ignore_ascii_case(channel.launcher_name()) && KNOWN_MARKERS.iter().any(|m| m.eq_ignore_ascii_case(&name))
}

fn game(channel: Channel, root: &Path, game_root: PathBuf) -> DiscoveredGame {
    let launch = LaunchSpec::Exec { program: root.join(LAUNCHER_EXE), args: Vec::new(), cwd: Some(root.to_path_buf()) };
    let mut game = DiscoveredGame::new(channel.game_id(), TITLE, launch);
    game.subtitle = channel.subtitle().map(str::to_string);
    // Exact exes rather than the whole folder: the per-game anti-cheat service lives under it too.
    game.process.exes = vec![game_root.join(SHIPPING_DIR).join(SHIPPING_EXE), game_root.join(BOOTSTRAP_EXE)];
    game.process.names = vec![SHIPPING_EXE.to_string(), BOOTSTRAP_EXE.to_string()];
    let art = vec![ArtRef::SteamStore { appid: STEAM_APPID }];
    game.art = ArtHints { cover: art.clone(), hero: art.clone(), logo: art };
    game.install_dir = Some(game_root);
    game
}

/// Comparable form of a folder path (case-insensitive on Windows).
fn dir_key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

fn is_inside(child: &Path, root: &Path) -> bool {
    dir_key(child).starts_with(&format!(r"{}\", dir_key(root)))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("ugl-infold-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&root).ok();
            std::fs::create_dir_all(root.join("AppData")).unwrap();
            Self { root }
        }

        fn file(&self, rel: &str, contents: &[u8]) -> PathBuf {
            let path = self.root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, contents).unwrap();
            path
        }

        fn launcher(&self, rel: &str) -> PathBuf {
            self.file(&format!(r"{rel}\launcher.exe"), b"");
            self.root.join(rel)
        }

        fn game(&self, rel: &str) -> PathBuf {
            self.file(&format!(r"{rel}\InfinityNikki.exe"), b"");
            self.file(&format!(r"{rel}\X6Game\Binaries\Win64\X6Game-Win64-Shipping.exe"), b"");
            self.root.join(rel)
        }

        fn config(&self, launcher_name: &str, contents: &str) {
            self.file(&format!(r"AppData\{launcher_name}\config.ini"), contents.as_bytes());
        }

        fn connector(&self, entries: Vec<UninstallEntry>) -> InfoldConnector {
            InfoldConnector {
                machine: Some(Machine {
                    entries,
                    base_dirs: vec![self.root.join("Program Files")],
                    local_app_data: Some(self.root.join("AppData")),
                }),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.root).ok();
        }
    }

    fn entry(name: &str, location: Option<&Path>) -> UninstallEntry {
        UninstallEntry {
            key: name.into(),
            display_name: Some(name.into()),
            publisher: Some("Papegames".into()),
            install_location: location.map(Path::to_path_buf),
            ..Default::default()
        }
    }

    fn exec(game: &DiscoveredGame) -> (&Path, &[String], Option<&Path>) {
        let LaunchSpec::Exec { program, args, cwd } = &game.launch else { panic!("{:?}", game.launch) };
        (program, args, cwd.as_deref())
    }

    #[test]
    fn global_from_installed_apps_opens_the_launcher() {
        let fx = Fixture::new("global");
        let root = fx.launcher("InfinityNikkiGlobal Launcher");
        let game_root = fx.game(r"InfinityNikkiGlobal Launcher\InfinityNikkiGlobal");
        let found =
            fx.connector(vec![entry("InfinityNikkiGlobal Launcher", Some(&root))]).discover_installed().unwrap();
        assert!(found.client_found);
        assert_eq!(found.games.len(), 1, "{:?}", found.games);
        let g = &found.games[0];
        assert_eq!(g.platform_game_id, "infinity-nikki-global");
        assert_eq!(g.title, "Infinity Nikki");
        assert_eq!(g.subtitle, None);
        assert_eq!(g.install_dir.as_deref(), Some(game_root.as_path()));
        assert!(g.uninstall.is_none());
        let launcher = root.join("launcher.exe");
        assert_eq!(exec(g), (launcher.as_path(), &[][..], Some(root.as_path())));
        assert_eq!(g.process.names, ["X6Game-Win64-Shipping.exe", "InfinityNikki.exe"]);
        assert_eq!(g.process.exes[0], game_root.join(r"X6Game\Binaries\Win64\X6Game-Win64-Shipping.exe"));
        assert!(g.process.dirs.is_empty());
        assert_eq!(g.art.cover, [ArtRef::SteamStore { appid: 3164330 }]);
    }

    #[test]
    fn china_uses_config_game_dir_and_opens_the_launcher() {
        let fx = Fixture::new("cn");
        // Found through the fixed-folder fallback; xstarter must never be spawned without `runas`.
        let root = fx.launcher(r"Program Files\InfinityNikki Launcher");
        fx.file(r"Program Files\InfinityNikki Launcher\1.3.2\xstarter.exe", b"");
        let game_root = fx.game(r"Games\Nikki");
        fx.config(
            "InfinityNikki Launcher",
            &format!(
                "\u{feff}PaperLauncherToken=secret\r\n[Download]\r\ngameDir = {} ; moved\r\n",
                game_root.to_string_lossy().replace('\\', "/")
            ),
        );
        fx.file(r"Games\Nikki\product.db", br#"{"name":"InfinityNikki Launcher","version":2828}"#);

        let found = fx.connector(Vec::new()).discover_installed().unwrap();
        assert_eq!(found.games.len(), 1, "{:?}", found.games);
        let g = &found.games[0];
        assert_eq!(g.platform_game_id, "infinity-nikki-cn");
        assert_eq!(g.subtitle.as_deref(), Some("China"));
        assert_eq!(g.install_dir.as_deref(), Some(game_root.as_path()));
        let launcher = root.join("launcher.exe");
        assert_eq!(exec(g), (launcher.as_path(), &[][..], Some(root.as_path())));
        assert!(found.warnings.is_empty(), "{:?}", found.warnings);
    }

    #[test]
    fn store_copies_are_left_to_their_connectors() {
        let fx = Fixture::new("store");
        // Channel switchers write a Steam game root into the China config; Epic has the same layout.
        fx.launcher(r"Lib\steamapps\common\Infinity Nikki");
        let steam = fx.game(r"Lib\steamapps\common\Infinity Nikki\InfinityNikki");
        fx.config("InfinityNikki Launcher", &format!("gameDir={}\n", steam.display()));
        fx.launcher(r"Epic\InfinityNikkiEpicLauncher");
        let epic = fx.game(r"Epic\InfinityNikkiEpicLauncher\InfinityNikkiEpic");
        fx.config("InfinityNikkiGlobal Launcher", &format!("gameDir={}\n", epic.display()));
        let connector = fx.connector(Vec::new());
        let found = connector.discover_installed().unwrap();
        assert!(!found.client_found);
        assert!(found.games.is_empty(), "{:?}", found.games);
        assert!(connector.client_app().is_none());

        // A real China launcher still ignores a gameDir that points into Steam.
        let root = fx.launcher(r"Program Files\InfinityNikki Launcher");
        let found = fx.connector(Vec::new()).discover_installed().unwrap();
        assert!(found.client_found);
        assert!(found.games.is_empty(), "{:?}", found.games);
        fx.game(r"Program Files\InfinityNikki Launcher\InfinityNikki");
        let found = fx.connector(Vec::new()).discover_installed().unwrap();
        assert_eq!(found.games[0].install_dir, Some(root.join("InfinityNikki")));
    }

    #[test]
    fn bilibili_from_display_icon() {
        let fx = Fixture::new("bili");
        let root = fx.launcher(r"E\InfinityNikkiBili Launcher");
        fx.game(r"E\InfinityNikkiBili Launcher\InfinityNikkiBili");
        let mut bili = entry("infinitynikkibili launcher", None);
        bili.display_icon = Some(format!("\"{}\",0", root.join("launcher.exe").display()));
        let found = fx.connector(vec![bili]).discover_installed().unwrap();
        assert_eq!(found.games.len(), 1, "{:?}", found.games);
        let g = &found.games[0];
        assert_eq!(g.platform_game_id, "infinity-nikki-cn-bilibili");
        assert_eq!(g.subtitle.as_deref(), Some("China · bilibili"));
        assert_eq!(exec(g).0, root.join("launcher.exe"));
    }

    #[test]
    fn launcher_found_through_uninstall_string() {
        let fx = Fixture::new("unins");
        let root = fx.launcher(r"X\InfinityNikki Launcher");
        fx.game(r"X\InfinityNikki Launcher\InfinityNikki");
        let mut cn = entry("InfinityNikki Launcher", None);
        cn.uninstall_string = Some(format!("\"{}\"", root.join("uninst.exe").display()));
        let found = fx.connector(vec![cn]).discover_installed().unwrap();
        assert_eq!(found.games.len(), 1);
        assert_eq!(exec(&found.games[0]).0, root.join("launcher.exe"));
    }

    #[test]
    fn stale_records_and_incomplete_folders_are_skipped() {
        let fx = Fixture::new("stale");
        // The installed-apps entry points at a removed folder; only the fixed folder exists.
        let root = fx.launcher(r"Program Files\InfinityNikki Launcher");
        // Default game folder without the Shipping exe, config pointing at a missing folder.
        fx.file(r"Program Files\InfinityNikki Launcher\InfinityNikki\InfinityNikki.exe", b"");
        fx.config("InfinityNikki Launcher", "[Download]\ngameDir=Z:/Gone/InfinityNikki\n");
        let found = fx
            .connector(vec![entry("InfinityNikki Launcher", Some(&fx.root.join("Old"))), entry("Other", Some(&root))])
            .discover_installed()
            .unwrap();
        assert!(found.client_found);
        assert!(found.games.is_empty(), "{:?}", found.games);
    }

    #[test]
    fn another_channels_folder_is_rejected() {
        let fx = Fixture::new("marker");
        fx.launcher(r"Program Files\InfinityNikki Launcher");
        fx.game(r"Program Files\InfinityNikki Launcher\InfinityNikki");
        fx.file(
            r"Program Files\InfinityNikki Launcher\InfinityNikki\product.db",
            br#"{"name":"InfinityNikkiSteam Launcher"}"#,
        );
        // The global launcher's own product.db name is unconfirmed, so it is accepted.
        fx.launcher(r"Program Files\InfinityNikkiGlobal Launcher");
        fx.game(r"Program Files\InfinityNikkiGlobal Launcher\InfinityNikkiGlobal");
        fx.file(
            r"Program Files\InfinityNikkiGlobal Launcher\InfinityNikkiGlobal\product.db",
            br#"{"name":"InfinityNikkiGlobal Launcher","version":"3000"}"#,
        );
        let found = fx.connector(Vec::new()).discover_installed().unwrap();
        let ids: Vec<_> = found.games.iter().map(|g| g.platform_game_id.as_str()).collect();
        assert_eq!(ids, ["infinity-nikki-global"]);
    }

    #[test]
    fn no_launcher_means_no_client() {
        let fx = Fixture::new("none");
        fx.game(r"Program Files\InfinityNikki Launcher\InfinityNikki");
        let connector = fx.connector(vec![entry("InfinityNikki Launcher", Some(&fx.root.join("missing")))]);
        let found = connector.discover_installed().unwrap();
        assert!(!found.client_found);
        assert!(found.games.is_empty());
        assert!(connector.client_app().is_none());
        assert!(connector.watch_dirs().is_empty());
    }

    #[test]
    fn client_app_and_watch_dirs() {
        let fx = Fixture::new("watch");
        let root = fx.launcher(r"Program Files\InfinityNikki Launcher");
        fx.config("InfinityNikki Launcher", "");
        let connector = fx.connector(Vec::new());
        assert_eq!(connector.client_app(), Some(ClientApp::Exe(root.join("launcher.exe"))));
        assert_eq!(connector.capabilities().launch_granularity, LaunchGranularity::ClientOnly);
        let dirs = connector.watch_dirs();
        assert_eq!(dirs.len(), 2);
        assert!(dirs[0].matches(&root.join("InfinityNikki")));
        assert!(dirs[1].matches(&fx.root.join(r"AppData\InfinityNikki Launcher\config.ini")));
    }

    #[test]
    fn malformed_files_do_not_panic() {
        let fx = Fixture::new("malformed");
        fx.launcher(r"Program Files\InfinityNikki Launcher");
        fx.game(r"Program Files\InfinityNikki Launcher\InfinityNikki");
        fx.file(r"Program Files\InfinityNikki Launcher\InfinityNikki\product.db", &[0xff, 0x00, b'{', 0xfe]);
        fx.config("InfinityNikki Launcher", "gameDir\ngameDir=\ngameDir=relative/path\n=\n\u{0}\u{1}");
        fx.launcher(r"Program Files\InfinityNikkiBili Launcher");
        fx.game(r"Program Files\InfinityNikkiBili Launcher\InfinityNikkiBili");
        fx.file(r"Program Files\InfinityNikkiBili Launcher\InfinityNikkiBili\product.db", &vec![b' '; 20 * 1024]);
        fx.file(r"AppData\InfinityNikkiBili Launcher\config.ini", &[0xff; 100]);
        let mut odd = entry("InfinityNikkiGlobal Launcher", None);
        odd.display_icon = Some(",".into());
        odd.uninstall_string = Some("\"".into());
        let found = fx.connector(vec![odd]).discover_installed().unwrap();
        let ids: Vec<_> = found.games.iter().map(|g| g.platform_game_id.as_str()).collect();
        assert_eq!(ids, ["infinity-nikki-cn", "infinity-nikki-cn-bilibili"]);
        assert_eq!(found.warnings.len(), 2, "{:?}", found.warnings);
    }

    #[test]
    fn parses_small_formats() {
        assert_eq!(game_dir_value("  GAMEDIR = E:/Nikki # note"), Some("E:/Nikki"));
        assert_eq!(game_dir_value("\u{feff}gameDir=E:/x"), Some("E:/x"));
        assert_eq!(game_dir_value("gameDirectory=E:/x"), None);
        assert_eq!(game_dir_value("gameDir=;x"), None);
        assert_eq!(
            clean_path("\"E:/InfinityNikki Launcher/InfinityNikki/\""),
            Some(PathBuf::from(r"E:\InfinityNikki Launcher\InfinityNikki"))
        );
        assert_eq!(clean_path("E:/"), Some(PathBuf::from(r"E:\")));
        assert_eq!(clean_path(" / "), None);
        assert_eq!(icon_path(r#""C:\L\launcher.exe",-3"#), Some(PathBuf::from(r"C:\L\launcher.exe")));
        assert_eq!(icon_path(r"C:\Odd, Name\launcher.exe"), Some(PathBuf::from(r"C:\Odd, Name\launcher.exe")));
        assert_eq!(icon_path(" ,0"), None);
        assert!(is_store_copy(Path::new(r"D:\SteamLibrary\SteamApps\common\Infinity Nikki")));
        assert!(is_store_copy(Path::new(r"D:\Epic\InfinityNikkiEpicLauncher\InfinityNikkiEpic")));
        assert!(!is_store_copy(Path::new(r"C:\Program Files\InfinityNikkiGlobal Launcher\InfinityNikkiGlobal")));
    }
}
