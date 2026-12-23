//! Gryphline connector: Hypergryph's PC launcher (GRYPHLINK globally,
//! 鹰角启动器 / Hypergryph Launcher in China, plus its Bilibili channel builds)
//! for Arknights: Endfield and the China PC client of Arknights.
//!
//! * Launcher: `<root>\Launcher.exe`, a bootstrapper for the real launcher in
//!   `<root>\<version>\Games.exe`. Found through, in order of how precisely
//!   each names the edition: its installed-apps entry under a fixed key, its
//!   `<brand>launcher-<launcher appcode>` URL protocol (enumerated by prefix,
//!   which also finds the separate Arknights Bilibili launcher), the
//!   launcher's own `install_path` setting, an installed-apps entry by display
//!   name (in case the key changes; the Bilibili builds' names are unknown, so
//!   this ranks below the exact records), then the default folders. All of
//!   these can outlive an uninstall, so a folder only counts while
//!   `Launcher.exe` exists in it.
//! * Installs: the launcher keeps no readable list of its games (each game's
//!   `config.ini` is AES-encrypted), so `<root>\games\*` is scanned for
//!   `Endfield.exe` / `Arknights.exe` next to a `config.ini`, the rule
//!   community launchers use. Endfield folders chosen elsewhere are found
//!   where the game last ran, per its own Unity `Player.log` /
//!   `Player-prev.log` (Windows' program-usage history is deliberately not
//!   read: it is not an install record). Such a copy belongs to the
//!   launcher whose folder contains it; when no `Launcher.exe` is above it,
//!   its `Endfield_Data\app.info` publisher (Gryphline or Hypergryph) picks
//!   the launcher, and a `Launcher.exe` that is not a detected launcher (a
//!   TapTap or Epic bundle) means the copy is someone else's. Steam and Epic
//!   copies (under `steamapps`, or inside a folder holding `.egstore`) belong
//!   to those connectors and are skipped.
//! * Launch: `Launcher.exe --game=endfield --reason=4` in the launcher folder,
//!   the official desktop shortcut. It opens the launcher on the game's page,
//!   where the user may still have to press Start. Running `Endfield.exe`
//!   directly fails since 1.6: the game refuses any parent but the launcher's
//!   signed `Games.exe`, and imitating that parent would bypass the check.
//!   Arknights' `--game` code is unknown, so it opens the launcher plainly.
//! * Uninstall: not offered. There is no per-game uninstall command; the
//!   launcher's Game Settings handle it.
//!
//! Read-only: never writes launcher files and never touches game files or the
//! anti-cheat.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::util::{UninstallEntry, first_command_token};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, LaunchSpec, PlatformId, ProcessHints, Result};

#[derive(Debug, Default)]
pub struct GryphlineConnector {
    /// Override for Windows' installed-apps list (tests).
    pub entries: Option<Vec<UninstallEntry>>,
    /// Override for the launcher's own records of its folder (or its
    /// `Launcher.exe`): URL protocol handlers and the `install_path` setting (tests).
    pub recorded_roots: Option<Vec<(Edition, PathBuf)>>,
    /// Override for the default launcher folders (tests).
    pub fallback_roots: Option<Vec<(Edition, PathBuf)>>,
    /// Override for folders Endfield was seen running from (tests).
    pub seen_dirs: Option<Vec<PathBuf>>,
}

/// Which build of the launcher; each has its own registry keys and region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edition {
    Global,
    China,
    Bilibili,
}

impl Edition {
    #[cfg(windows)]
    const ALL: [Edition; 3] = [Edition::Global, Edition::China, Edition::Bilibili];

    /// Region part of `platform_game_id`.
    fn id(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::China => "cn",
            Self::Bilibili => "bilibili",
        }
    }

    fn subtitle(self) -> Option<&'static str> {
        match self {
            Self::Global => None,
            Self::China => Some("China"),
            Self::Bilibili => Some("China · bilibili"),
        }
    }

    fn from_uninstall_key(key: &str) -> Option<Self> {
        [
            (Self::Global, "d9f71f86325c5b9733268efda40413c8"),
            (Self::China, "33a0a6296a20400d503c59ac0fd6341e"),
            (Self::Bilibili, "d957df99efbdf610162fd47c00ceaba7"),
        ]
        .into_iter()
        .find(|(_, k)| key.eq_ignore_ascii_case(k))
        .map(|(e, _)| e)
    }

    /// Display names the launchers register (the Bilibili builds' are unknown).
    fn from_display_name(name: &str) -> Option<Self> {
        match name.trim().to_lowercase().as_str() {
            "gryphlink" | "gryphline launcher" => Some(Self::Global),
            "hypergryph launcher" | "鹰角启动器" => Some(Self::China),
            _ => None,
        }
    }

    /// The edition behind a `<brand>launcher-<launcher appcode>` URL protocol.
    /// An unknown `hypergryphlauncher` appcode is skipped: its region is
    /// unknown and it may be the TapTap build, whose `Launcher.exe` refuses to
    /// start on its own.
    fn from_protocol(name: &str) -> Option<Self> {
        let (brand, appcode) = name.split_once('-')?;
        let known = [
            (Self::Global, "TiaytKBUIEdoEwRT"),
            (Self::China, "abYeZZ16BPluCFyT"),
            (Self::Bilibili, "RhAij5MdwvTWpQ8N"),
            // The Arknights Bilibili launcher.
            (Self::Bilibili, "Ae1Pa3Oi2PRHpLAP"),
        ]
        .into_iter()
        .find(|(_, code)| appcode.eq_ignore_ascii_case(code))
        .map(|(e, _)| e);
        if brand.eq_ignore_ascii_case("gryphlinklauncher") {
            Some(known.unwrap_or(Self::Global))
        } else if brand.eq_ignore_ascii_case("hypergryphlauncher") {
            known
        } else {
            None
        }
    }

    /// `HKCU` key whose `install_path` value names the launcher folder.
    #[cfg(windows)]
    fn settings_key(self) -> Option<&'static str> {
        match self {
            Self::Global => Some(r"Software\GRYPHLINK\Launcher\94005b4608518100ed8df1d8107356a8"),
            Self::China => Some(r"Software\Hypergryph\Launcher\7cadd91e975e03634d178312268c57d6"),
            Self::Bilibili => None,
        }
    }

    #[cfg(windows)]
    fn default_folder(self) -> Option<&'static str> {
        match self {
            Self::Global => Some("GRYPHLINK"),
            Self::China => Some("Hypergryph Launcher"),
            Self::Bilibili => None,
        }
    }
}

/// A launcher folder confirmed on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Launcher {
    edition: Edition,
    root: PathBuf,
}

impl Launcher {
    fn exe(&self) -> PathBuf {
        self.root.join("Launcher.exe")
    }
}

struct KnownGame {
    key: &'static str,
    title: &'static str,
    exe: &'static str,
    /// The launcher's `--game=` code, when known.
    launcher_code: Option<&'static str>,
    art: fn() -> ArtHints,
}

const ENDFIELD: KnownGame = KnownGame {
    key: "endfield",
    title: "Arknights: Endfield",
    exe: "Endfield.exe",
    launcher_code: Some("endfield"),
    art: || {
        let steam = ArtRef::SteamStore { appid: 4732690 };
        let pages = ["https://endfield.gryphline.com/", "https://endfield.hypergryph.com/"]
            .map(|p| ArtRef::PageImage { page: p.into() });
        let with_pages = [vec![steam.clone()], pages.to_vec()].concat();
        ArtHints { cover: with_pages.clone(), hero: with_pages, logo: vec![steam] }
    },
};

const ARKNIGHTS: KnownGame = KnownGame {
    key: "arknights",
    title: "Arknights",
    exe: "Arknights.exe",
    launcher_code: None,
    art: || {
        let sgdb = vec![ArtRef::SteamGridDb { title: "Arknights".into(), steam_appid: None }];
        ArtHints { cover: sgdb.clone(), hero: sgdb, logo: Vec::new() }
    },
};

const GAMES: [&KnownGame; 2] = [&ENDFIELD, &ARKNIGHTS];

impl PlatformConnector for GryphlineConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Gryphline
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            // Opens the launcher on the game's page rather than starting it.
            launch: Support::DeepLink,
            launch_granularity: LaunchGranularity::ClientOnly,
            uninstall: Support::None,
        }
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.launchers().first().map(|l| ClientApp::Exe(l.exe()))
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        let mut out = Vec::new();
        for games in self.launchers().iter().map(|l| l.root.join("games")).filter(|d| d.is_dir()) {
            // A game folder appears when its download starts; the exe and
            // `config.ini` that make it count arrive later, inside it.
            out.extend(subdirs(&games).into_iter().map(|d| WatchDir::new(d, &["exe", "ini"])));
            out.push(WatchDir::new(games, &[]));
        }
        out
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let launchers = self.launchers();
        let mut discovery = Discovery { client_found: !launchers.is_empty(), ..Default::default() };
        if launchers.is_empty() {
            return Ok(discovery);
        }
        let mut found: Vec<(PathBuf, &KnownGame, &Launcher)> = Vec::new();
        for launcher in &launchers {
            for dir in subdirs(&launcher.root.join("games")) {
                if let Some(known) = installed_game(&dir) {
                    found.push((dir, known, launcher));
                }
            }
        }
        for dir in self.seen_dirs.clone().unwrap_or_else(default_seen_dirs) {
            if !installed_game(&dir).is_some_and(|k| k.key == ENDFIELD.key) {
                continue;
            }
            if let Some(launcher) = owning_launcher(&dir, &launchers) {
                found.push((dir, &ENDFIELD, launcher));
            }
        }

        let mut seen_dirs = HashSet::new();
        let mut kept: HashMap<String, PathBuf> = HashMap::new();
        for (dir, known, launcher) in found {
            if !seen_dirs.insert(dir_key(&dir)) {
                continue;
            }
            let game = make_game(known, dir.clone(), launcher);
            if let Some(first) = kept.get(&game.platform_game_id) {
                discovery.warnings.push(format!(
                    "{} ({}) is installed in both {} and {}; only the first is listed",
                    game.title,
                    launcher.edition.subtitle().unwrap_or("Global"),
                    first.display(),
                    dir.display()
                ));
                continue;
            }
            kept.insert(game.platform_game_id.clone(), dir);
            discovery.games.push(game);
        }
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title).then(a.platform_game_id.cmp(&b.platform_game_id)));
        Ok(discovery)
    }
}

impl GryphlineConnector {
    /// Launcher folders on disk. When several records name the same folder,
    /// the one that names the edition most precisely labels it: exact
    /// uninstall keys, the launcher's own records, display names, then the
    /// default folders.
    fn launchers(&self) -> Vec<Launcher> {
        let entries = self.entries.clone().unwrap_or_else(ugl_core::util::uninstall_entries);
        let recorded = self.recorded_roots.clone().unwrap_or_else(default_recorded_roots);
        let fallback = self.fallback_roots.clone().unwrap_or_else(default_fallback_roots);
        let roots_of =
            |e: &UninstallEntry, edition: Edition| entry_roots(e).map(move |p| (edition, p)).collect::<Vec<_>>();
        let exact = entries.iter().filter_map(|e| Some(roots_of(e, Edition::from_uninstall_key(&e.key)?)));
        let named =
            entries.iter().filter_map(|e| Some(roots_of(e, Edition::from_display_name(e.display_name.as_deref()?)?)));

        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (edition, path) in exact.flatten().chain(recorded).chain(named.flatten()).chain(fallback) {
            let Some(root) = launcher_root(&path) else { continue };
            if seen.insert(dir_key(&root)) {
                out.push(Launcher { edition, root });
            }
        }
        out
    }
}

/// `InstallLocation`, or the folder of the uninstaller (`<root>\Uninstall.exe`).
fn entry_roots(e: &UninstallEntry) -> impl Iterator<Item = PathBuf> {
    let uninstaller = e
        .uninstall_string
        .as_deref()
        .and_then(first_command_token)
        .and_then(|exe| Path::new(&exe).parent().map(Path::to_path_buf));
    e.install_location.clone().into_iter().chain(uninstaller)
}

/// The launcher folder for a recorded folder or `Launcher.exe` path, if the
/// launcher is really there and is not a store build's bundled copy.
fn launcher_root(path: &Path) -> Option<PathBuf> {
    let path =
        if path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("launcher.exe")) { path.parent()? } else { path };
    let root: PathBuf = path.components().collect();
    (root.is_absolute() && root.join("Launcher.exe").is_file() && !is_store_build(&root)).then_some(root)
}

/// Steam and Epic copies share exe names and data folders with the launcher's.
/// Epic's `.egstore` sits in the install's top folder, which may be a parent.
fn is_store_build(dir: &Path) -> bool {
    dir.ancestors()
        .any(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("steamapps")) || a.join(".egstore").is_dir())
}

/// The game installed in `dir`: its exe next to the launcher's `config.ini`.
fn installed_game(dir: &Path) -> Option<&'static KnownGame> {
    if !dir.is_absolute() || !dir.join("config.ini").is_file() || is_store_build(dir) {
        return None;
    }
    GAMES.into_iter().find(|g| dir.join(g.exe).is_file())
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    out.sort();
    out
}

fn make_game(known: &KnownGame, dir: PathBuf, launcher: &Launcher) -> DiscoveredGame {
    let args = known.launcher_code.map(|c| vec![format!("--game={c}"), "--reason=4".into()]).unwrap_or_default();
    let launch = LaunchSpec::Exec { program: launcher.exe(), args, cwd: Some(launcher.root.clone()) };
    let mut game = DiscoveredGame::new(format!("{}_{}", known.key, launcher.edition.id()), known.title, launch);
    game.subtitle = launcher.edition.subtitle().map(str::to_string);
    // The anti-cheat can hide the elevated game's path; its name is the fallback.
    game.process = ProcessHints {
        dirs: vec![dir.clone()],
        exes: vec![dir.join(known.exe)],
        names: vec![known.exe.to_string()],
        ..Default::default()
    };
    game.install_dir = Some(dir);
    game.art = (known.art)();
    game
}

/// The launcher serving an Endfield copy found outside `<root>\games`. A
/// `Launcher.exe` in its folder or above decides: a detected launcher owns
/// it, any other (TapTap's, an Epic bundle's) means it isn't ours. Otherwise
/// the publisher picks the launcher.
fn owning_launcher<'a>(dir: &Path, launchers: &'a [Launcher]) -> Option<&'a Launcher> {
    if let Some(root) = dir.ancestors().find(|a| a.join("Launcher.exe").is_file()) {
        let key = dir_key(root);
        return launchers.iter().find(|l| dir_key(&l.root) == key);
    }
    endfield_publisher(dir).and_then(|p| launcher_for(launchers, p))
}

/// Game folders named in a Unity log: any `X:\...\Endfield_Data` path, with
/// either slash.
fn logged_game_dirs(log: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in log.lines() {
        // ASCII lowercasing keeps byte offsets, so they index `line` too.
        let Some(end) = line.to_ascii_lowercase().find("endfield_data") else { continue };
        let bytes = &line.as_bytes()[..end];
        if !matches!(bytes.last(), Some(b'\\' | b'/')) {
            continue;
        }
        let start = (0..bytes.len().saturating_sub(2)).rev().find(|&i| {
            bytes[i].is_ascii_alphabetic()
                && bytes[i + 1] == b':'
                && matches!(bytes[i + 2], b'\\' | b'/')
                && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        });
        let Some(start) = start else { continue };
        let dir: PathBuf = PathBuf::from(line[start..end].replace('/', "\\")).components().collect();
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// Game folders named in the given log files (newest first); unreadable files are skipped.
fn logged_dirs_in(logs: &[PathBuf]) -> Vec<PathBuf> {
    logs.iter().filter_map(|log| read_capped(log, 8 << 20)).flat_map(|text| logged_game_dirs(&text)).collect()
}

/// The edition family that published an Endfield copy, from
/// `Endfield_Data\app.info` (line 1 company, line 2 product). Bilibili and
/// China builds both say Hypergryph.
fn endfield_publisher(dir: &Path) -> Option<Edition> {
    let text = read_capped(&dir.join(r"Endfield_Data\app.info"), 4096)?;
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
    let company = lines.next()?;
    if !lines.next()?.eq_ignore_ascii_case("endfield") {
        return None;
    }
    if company.eq_ignore_ascii_case("gryphline") {
        Some(Edition::Global)
    } else if company.eq_ignore_ascii_case("hypergryph") {
        Some(Edition::China)
    } else {
        None
    }
}

/// The installed launcher that serves a publisher's copies.
fn launcher_for(launchers: &[Launcher], publisher: Edition) -> Option<&Launcher> {
    let accepts = |e: Edition| match publisher {
        Edition::Global => e == Edition::Global,
        Edition::China | Edition::Bilibili => e != Edition::Global,
    };
    launchers.iter().find(|l| l.edition == publisher).or_else(|| launchers.iter().find(|l| accepts(l.edition)))
}

/// At most `limit` bytes of a text file, decoded leniently.
fn read_capped(path: &Path, limit: u64) -> Option<String> {
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(limit).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Comparable form of a folder path (case-insensitive on Windows).
fn dir_key(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase()
}

/// Where Endfield last ran. Unity keeps the last two runs' logs; the log
/// folders are shared with the Steam/Epic (Gryphline) and bilibili/TapTap
/// (Hypergryph) builds, whose copies the ownership checks then skip.
fn default_seen_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("USERPROFILE") else { return Vec::new() };
    let low = PathBuf::from(home).join(r"AppData\LocalLow");
    let logs: Vec<PathBuf> = ["Gryphline", "HyperGryph"]
        .into_iter()
        .flat_map(|vendor| ["Player.log", "Player-prev.log"].map(|f| low.join(vendor).join("Endfield").join(f)))
        .collect();
    logged_dirs_in(&logs)
}

#[cfg(windows)]
fn default_recorded_roots() -> Vec<(Edition, PathBuf)> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER};
    let mut out: Vec<(Edition, PathBuf)> = RegKey::predef(HKEY_CLASSES_ROOT)
        .enum_keys()
        .flatten()
        .filter_map(|name| Some((Edition::from_protocol(&name)?, ugl_core::util::protocol_handler_exe(&name)?)))
        .collect();
    for edition in Edition::ALL {
        let Some(key) = edition.settings_key() else { continue };
        let value = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(key)
            .ok()
            .and_then(|k| k.get_value::<String, _>("install_path").ok());
        if let Some(path) = value {
            out.push((edition, PathBuf::from(path.trim().trim_matches('"'))));
        }
    }
    out
}

#[cfg(not(windows))]
fn default_recorded_roots() -> Vec<(Edition, PathBuf)> {
    Vec::new()
}

#[cfg(windows)]
fn default_fallback_roots() -> Vec<(Edition, PathBuf)> {
    let mut out = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        let Some(base) = std::env::var_os(var).map(PathBuf::from) else { continue };
        out.extend(Edition::ALL.into_iter().filter_map(|e| Some((e, base.join(e.default_folder()?)))));
    }
    out
}

#[cfg(not(windows))]
fn default_fallback_roots() -> Vec<(Edition, PathBuf)> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("ugl-gryphline-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&root).ok();
            std::fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn launcher(&self, rel: &str) -> PathBuf {
            let dir = self.root.join(rel);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("Launcher.exe"), b"").unwrap();
            std::fs::write(dir.join("Uninstall.exe"), b"").unwrap();
            dir
        }

        /// A game folder with the given files (empty contents).
        fn game(&self, rel: &str, files: &[&str]) -> PathBuf {
            let dir = self.root.join(rel);
            std::fs::create_dir_all(&dir).unwrap();
            for f in files {
                let path = dir.join(f);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, b"").unwrap();
            }
            dir
        }

        /// An Endfield copy outside any launcher's games folder, by publisher.
        fn custom_endfield(&self, rel: &str, publisher: &str) -> PathBuf {
            let dir = self.game(rel, &["Endfield.exe", "config.ini", r"Endfield_Data\app.info"]);
            std::fs::write(dir.join(r"Endfield_Data\app.info"), format!("\u{feff}{publisher}\r\nEndfield\r\n"))
                .unwrap();
            dir
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.root).ok();
        }
    }

    fn connector(entries: Vec<UninstallEntry>, recorded: Vec<(Edition, PathBuf)>) -> GryphlineConnector {
        GryphlineConnector {
            entries: Some(entries),
            recorded_roots: Some(recorded),
            fallback_roots: Some(Vec::new()),
            seen_dirs: Some(Vec::new()),
        }
    }

    fn entry(key: &str, name: &str, location: Option<&Path>, uninstall: Option<String>) -> UninstallEntry {
        UninstallEntry {
            key: key.into(),
            display_name: Some(name.into()),
            install_location: location.map(Path::to_path_buf),
            uninstall_string: uninstall,
            ..Default::default()
        }
    }

    #[test]
    fn finds_global_endfield_through_its_uninstall_key() {
        let fx = Fixture::new("global");
        let root = fx.launcher("GRYPHLINK");
        let game = fx.game(r"GRYPHLINK\games\EndField Game", &["Endfield.exe", "config.ini"]);
        let c = connector(vec![entry("d9f71f86325c5b9733268efda40413c8", "GRYPHLINK", Some(&root), None)], vec![]);

        let found = c.discover_installed().unwrap();
        assert!(found.client_found);
        assert_eq!(found.games.len(), 1, "{:?}", found.games);
        let g = &found.games[0];
        assert_eq!(g.platform_game_id, "endfield_global");
        assert_eq!(g.title, "Arknights: Endfield");
        assert_eq!(g.subtitle, None);
        assert_eq!(g.install_dir.as_deref(), Some(game.as_path()));
        assert_eq!(
            g.launch,
            LaunchSpec::Exec {
                program: root.join("Launcher.exe"),
                args: vec!["--game=endfield".into(), "--reason=4".into()],
                cwd: Some(root.clone()),
            }
        );
        assert!(g.uninstall.is_none());
        assert_eq!(g.process.names, ["Endfield.exe"]);
        assert_eq!(g.process.exes, [game.join("Endfield.exe")]);
        assert_eq!(g.art.logo, [ArtRef::SteamStore { appid: 4732690 }]);
        assert_eq!(c.client_app(), Some(ClientApp::Exe(root.join("Launcher.exe"))));
        assert_eq!(c.watch_dirs(), [WatchDir::new(&game, &["exe", "ini"]), WatchDir::new(root.join("games"), &[])]);
    }

    #[test]
    fn finds_china_launcher_by_display_name_and_both_games() {
        let fx = Fixture::new("cn");
        let root = fx.launcher("Hypergryph Launcher");
        fx.game(r"Hypergryph Launcher\games\Arknights Endfield", &["Endfield.exe", "config.ini"]);
        fx.game(r"Hypergryph Launcher\games\Arknights", &["Arknights.exe", "config.ini"]);
        // Unknown key, no InstallLocation: the uninstaller's folder is the root.
        let uninstall = format!("\"{}\" /S", root.join("Uninstall.exe").display());
        let c = connector(vec![entry("renamed", "鹰角启动器", None, Some(uninstall))], vec![]);

        let found = c.discover_installed().unwrap();
        let ids: Vec<_> = found.games.iter().map(|g| (g.platform_game_id.as_str(), g.subtitle.as_deref())).collect();
        assert_eq!(ids, [("arknights_cn", Some("China")), ("endfield_cn", Some("China"))]);
        let LaunchSpec::Exec { program, args, .. } = &found.games[0].launch else { panic!() };
        assert_eq!(program, &root.join("Launcher.exe"));
        assert!(args.is_empty(), "Arknights has no known --game code");
    }

    #[test]
    fn finds_bilibili_launcher_from_its_protocol_handler() {
        let fx = Fixture::new("bili");
        let root = fx.launcher("Bili Launcher");
        fx.game(r"Bili Launcher\games\Endfield", &["Endfield.exe", "config.ini"]);
        let c = connector(vec![], vec![(Edition::Bilibili, root.join("Launcher.exe"))]);
        let found = c.discover_installed().unwrap();
        assert_eq!(found.games.len(), 1);
        assert_eq!(found.games[0].platform_game_id, "endfield_bilibili");
        assert_eq!(found.games[0].subtitle.as_deref(), Some("China · bilibili"));
    }

    #[test]
    fn maps_protocol_names_to_editions() {
        let cases = [
            ("gryphlinklauncher-TiaytKBUIEdoEwRT", Some(Edition::Global)),
            ("hypergryphlauncher-abYeZZ16BPluCFyT", Some(Edition::China)),
            ("HYPERGRYPHLAUNCHER-rhaij5mdwvtwpq8n", Some(Edition::Bilibili)),
            ("hypergryphlauncher-Ae1Pa3Oi2PRHpLAP", Some(Edition::Bilibili)),
            ("gryphlinklauncher-SomeFutureCode", Some(Edition::Global)),
            ("hypergryphlauncher-UnknownTapTap", None),
            ("hypergryphlauncher", None),
            ("gryphlinelauncher-TiaytKBUIEdoEwRT", None),
            ("steam", None),
            ("", None),
        ];
        for (name, edition) in cases {
            assert_eq!(Edition::from_protocol(name), edition, "{name}");
        }
    }

    #[test]
    fn precise_records_label_shared_folders() {
        let fx = Fixture::new("labels");
        let root = fx.launcher("Hypergryph Launcher");
        fx.game(r"Hypergryph Launcher\games\Endfield", &["Endfield.exe", "config.ini"]);
        // An exact uninstall key beats a display name and a protocol handler.
        let mut c = connector(
            vec![
                entry("x", "Hypergryph Launcher", Some(&root), None),
                entry("d957df99efbdf610162fd47c00ceaba7", "Hypergryph Launcher", Some(&root), None),
            ],
            vec![(Edition::China, root.join(r"Launcher.exe"))],
        );
        assert_eq!(c.launchers(), [Launcher { edition: Edition::Bilibili, root: root.clone() }]);
        assert_eq!(c.discover_installed().unwrap().games[0].platform_game_id, "endfield_bilibili");

        // Without that key, the Bilibili protocol handler beats the shared
        // CN display name, which beats a default folder.
        c.entries = Some(vec![entry("x", "鹰角启动器", Some(&root), None)]);
        c.recorded_roots = Some(vec![(Edition::Bilibili, root.join("Launcher.exe"))]);
        c.fallback_roots = Some(vec![(Edition::Global, root.clone())]);
        assert_eq!(c.launchers(), [Launcher { edition: Edition::Bilibili, root: root.clone() }]);
        c.recorded_roots = Some(Vec::new());
        assert_eq!(c.launchers(), [Launcher { edition: Edition::China, root }]);
    }

    #[test]
    fn skips_stale_records_and_incomplete_or_store_folders() {
        let fx = Fixture::new("stale");
        let root = fx.launcher("GRYPHLINK");
        fx.game(r"GRYPHLINK\games\No Exe", &["config.ini"]);
        fx.game(r"GRYPHLINK\games\No Config", &["Endfield.exe"]);
        fx.game(r"GRYPHLINK\games\Epic Copy", &["Endfield.exe", "config.ini", r".egstore\x.manifest"]);
        let gone = fx.root.join("Old Launcher");
        let c = connector(
            vec![entry("33a0a6296a20400d503c59ac0fd6341e", "鹰角启动器", Some(&gone), None)],
            vec![(Edition::Global, root.clone()), (Edition::China, gone.join("Launcher.exe"))],
        );
        assert_eq!(c.launchers(), [Launcher { edition: Edition::Global, root }]);
        let found = c.discover_installed().unwrap();
        assert!(found.client_found);
        assert!(found.games.is_empty(), "{:?}", found.games);
    }

    #[test]
    fn no_launcher_means_no_client_even_with_leftover_records() {
        let fx = Fixture::new("none");
        let gone = fx.root.join("GRYPHLINK");
        let mut c = connector(
            vec![entry("d9f71f86325c5b9733268efda40413c8", "GRYPHLINK", Some(&gone), None)],
            vec![(Edition::Global, gone.clone())],
        );
        c.fallback_roots = Some(vec![(Edition::China, fx.root.join("Hypergryph Launcher"))]);
        c.seen_dirs = Some(vec![gone.join(r"games\EndField Game")]);
        let found = c.discover_installed().unwrap();
        assert!(!found.client_found);
        assert!(found.games.is_empty());
        assert!(c.client_app().is_none());
        assert!(c.watch_dirs().is_empty());
    }

    #[test]
    fn seen_copies_go_to_the_publishers_launcher() {
        let fx = Fixture::new("seen");
        let global = fx.launcher("GRYPHLINK");
        let cn = fx.launcher("Hypergryph Launcher");
        let custom = fx.custom_endfield(r"D Games\Arknights Endfield", "Hypergryph");
        // Steam copies, and Epic copies nested below the `.egstore` folder,
        // belong to those connectors.
        let steam = fx.custom_endfield(r"steamapps\common\Arknights Endfield", "Gryphline");
        let epic = fx.custom_endfield(r"Epic\ArknightsEndfield\games\Endfield", "Gryphline");
        std::fs::create_dir_all(fx.root.join(r"Epic\ArknightsEndfield\.egstore")).unwrap();
        let mut c = connector(vec![], vec![(Edition::Global, global), (Edition::China, cn.clone())]);
        c.seen_dirs = Some(vec![custom.clone(), steam, epic, fx.root.join("missing")]);

        let found = c.discover_installed().unwrap();
        assert_eq!(found.games.len(), 1, "{:?}", found.games);
        let g = &found.games[0];
        assert_eq!(g.platform_game_id, "endfield_cn");
        assert_eq!(g.install_dir.as_deref(), Some(custom.as_path()));
        let LaunchSpec::Exec { program, .. } = &g.launch else { panic!() };
        assert_eq!(program, &cn.join("Launcher.exe"));
    }

    #[test]
    fn seen_copies_follow_the_launcher_folder_above_them() {
        let fx = Fixture::new("seen-owner");
        let global = fx.launcher("GRYPHLINK");
        let cn = fx.launcher("Hypergryph Launcher");
        // A TapTap build bundles its own Launcher.exe: not ours, even though
        // its publisher matches an installed launcher.
        fx.launcher("TapTap Endfield");
        let taptap = fx.custom_endfield(r"TapTap Endfield\games\Endfield", "Hypergryph");
        // A copy nested inside a detected launcher's folder belongs to it.
        let nested = fx.custom_endfield(r"Hypergryph Launcher\Other\Endfield", "Gryphline");
        // No CN-family launcher for a Hypergryph copy with no launcher above it.
        let orphan = fx.custom_endfield(r"Games\Endfield", "Hypergryph");
        let mut c = connector(vec![], vec![(Edition::Global, global.clone()), (Edition::China, cn.clone())]);
        c.seen_dirs = Some(vec![taptap, nested.clone()]);
        let found = c.discover_installed().unwrap();
        assert_eq!(found.games.len(), 1, "{:?}", found.games);
        assert_eq!(found.games[0].platform_game_id, "endfield_cn");
        assert_eq!(found.games[0].install_dir.as_deref(), Some(nested.as_path()));

        c.recorded_roots = Some(vec![(Edition::Global, global)]);
        c.seen_dirs = Some(vec![orphan]);
        assert!(c.discover_installed().unwrap().games.is_empty());
    }

    #[test]
    fn duplicate_installs_are_listed_once_with_a_warning() {
        let fx = Fixture::new("dup");
        let root = fx.launcher("GRYPHLINK");
        let first = fx.game(r"GRYPHLINK\games\A", &["Endfield.exe", "config.ini"]);
        fx.game(r"GRYPHLINK\games\B", &["Endfield.exe", "config.ini"]);
        let mut c = connector(vec![], vec![(Edition::Global, root)]);
        // The same folder seen again through a log is not a duplicate.
        c.seen_dirs = Some(vec![first.clone()]);
        let found = c.discover_installed().unwrap();
        assert_eq!(found.games.len(), 1);
        assert_eq!(found.games[0].install_dir.as_deref(), Some(first.as_path()));
        assert_eq!(found.warnings.len(), 1, "{:?}", found.warnings);
    }

    #[test]
    fn reads_seen_folders_from_logs() {
        let log = "x 'D:/GRYPHLINK/games/EndField Game/Endfield_Data/Managed'\n\
                   [e:\\Games\\Endfield\\Endfield_Data\\a]\n\
                   relative/Endfield_Data/x\nC:Endfield_Data\nEndfield_Data\n\u{0}\u{fffd}é:\\x\\Endfield_Data\n";
        assert_eq!(
            logged_game_dirs(log),
            [PathBuf::from(r"D:\GRYPHLINK\games\EndField Game"), PathBuf::from(r"e:\Games\Endfield")]
        );
        assert!(logged_game_dirs("").is_empty());

        let fx = Fixture::new("logs");
        let a = fx.root.join("Player.log");
        let b = fx.root.join("Player-prev.log");
        std::fs::write(&a, "Mono path[0] = 'C:/A/Endfield_Data/Managed'\n").unwrap();
        std::fs::write(
            &b,
            b"\xff\xfe\x00\x00Endfield_Data\n\\\\Endfield_Data\nQ:Endfield_Data\nC:\\B\\Endfield_Data\n",
        )
        .unwrap();
        assert_eq!(
            logged_dirs_in(&[a, fx.root.join("missing.log"), fx.root.clone(), b]),
            [PathBuf::from(r"C:\A"), PathBuf::from(r"C:\B")]
        );
    }

    #[test]
    fn tolerates_garbage_app_info() {
        let fx = Fixture::new("garbage");
        let dir = fx.game("g", &["Endfield.exe", "config.ini", r"Endfield_Data\app.info"]);
        for junk in [&b"\xff\xfe\x00"[..], b"", b"Gryphline", b"Gryphline\nArknights\n", b"Yostar\nEndfield"] {
            std::fs::write(dir.join(r"Endfield_Data\app.info"), junk).unwrap();
            assert_eq!(endfield_publisher(&dir), None, "{junk:?}");
        }
        std::fs::write(dir.join(r"Endfield_Data\app.info"), "Gryphline\nEndfield").unwrap();
        assert_eq!(endfield_publisher(&dir), Some(Edition::Global));
    }

    #[test]
    fn malformed_records_do_not_panic() {
        let fx = Fixture::new("malformed");
        let file = fx.root.join("Launcher.exe");
        std::fs::write(&file, b"").unwrap();
        let mut c = connector(
            vec![
                UninstallEntry { key: String::new(), ..Default::default() },
                entry("d9f71f86325c5b9733268efda40413c8", "", Some(Path::new("")), Some("\"".into())),
                entry("33a0a6296a20400d503c59ac0fd6341e", "鹰角启动器", Some(&file), Some("   ".into())),
            ],
            vec![(Edition::Global, PathBuf::new()), (Edition::China, PathBuf::from("Launcher.exe"))],
        );
        c.fallback_roots = Some(vec![(Edition::Global, PathBuf::from("relative"))]);
        c.seen_dirs = Some(vec![PathBuf::new(), PathBuf::from("Endfield.exe"), fx.root.clone(), file.clone()]);
        let found = c.discover_installed().unwrap();
        // `fx.root` holds a Launcher.exe, so it is a (game-less) launcher folder.
        assert!(found.client_found);
        assert!(found.games.is_empty());
    }
}
