//! HoYoPlay connector (HoYoverse's launcher for Genshin Impact, Honkai: Star
//! Rail, Zenless Zone Zero, Honkai Impact 3rd and newer titles), global and
//! China editions.
//!
//! * Launcher: `HKCU\Software\<company>\HYP\<generation>\InstallPath` (company
//!   `Cognosphere` for global, `miHoYo` for China), falling back to the
//!   `HYP-<region>` URL protocol handler. `launcher.exe` lives there.
//! * Installs: `%AppData%\<company>\HYP\<generation>\data\gamedata.dat`, an
//!   MMKV store with one JSON record per game (and per Honkai Impact 3rd
//!   regional package): `gameBiz`, `packageName`, `persistentInstallPath`,
//!   `installPath`, `gameInstallStatus.gameExeName`, `playStatus.lastPlayTime`.
//!   The launcher
//!   pre-fills `installPath` for games that are not installed and does not
//!   update it when the folder is moved, so a game only counts when its exe
//!   exists there. Game folders under `<launcher>\games` are scanned as a
//!   fallback: each has a `config.ini` whose `uapc` JSON names its game biz.
//!   China's bilibili builds ship their own launcher per game and record the
//!   folder under `HKCU\Software\miHoYo\HYP\standalone\...\GameInstallPath`.
//! * Launch: the game executable directly, as Starward and Playnite do. These
//!   games require elevation, so Windows shows a UAC prompt. (HoYoPlay's
//!   `--game=<biz>` only opens the game's page in the launcher.)
//! * Uninstall: `launcher.exe --uninstall_game=<biz>`, the command HoYoPlay
//!   registers for each game in Windows' installed-apps list.
//! * Updates: a running or interrupted update is HoYoPlay's `downloading`
//!   flag or a `downloading_mode` in the game's `config.ini`. Updates that are
//!   out but not started are only known online, so each game carries an
//!   [`UpdateCheck`]: its installed `game_version` (from `config.ini`) and
//!   HoYoPlay's public `getGameBranches` list, which the app's update worker
//!   reads with [`latest_versions`]. Both open HoYoPlay on the game's page
//!   (`launcher.exe --game=<biz>`), where the update is started.
//!
//! Read-only: never writes HoYoPlay's files and never touches game files or
//! the anti-cheat driver.

mod mmkv;

use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{
    ArtHints, ArtRef, DiscoveredGame, LaunchSpec, PlatformId, Result, UpdateCheck, UpdateFeed, UpdateState,
    UpdateStatus,
};

#[derive(Debug, Default)]
pub struct HoyoplayConnector {
    /// Override for the launcher editions found on this PC (tests).
    pub editions: Option<Vec<Edition>>,
}

/// One HoYoPlay install (global or China).
#[derive(Debug, Clone)]
pub struct Edition {
    pub region: Region,
    /// HoYoPlay's folder (holds `launcher.exe` and, by default, `games\`).
    pub launcher_dir: Option<PathBuf>,
    /// `%AppData%\<company>\HYP`.
    pub data_dir: Option<PathBuf>,
    /// Game install paths recorded in the registry, as `(game biz, folder)`.
    pub registry_games: Vec<(String, PathBuf)>,
    /// Games with their own standalone launcher (China's bilibili builds).
    pub standalone_games: Vec<(String, PathBuf)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Global,
    China,
}

impl Region {
    const ALL: [Region; 2] = [Region::Global, Region::China];

    fn company(self) -> &'static str {
        match self {
            Self::Global => "Cognosphere",
            Self::China => "miHoYo",
        }
    }

    fn protocol(self) -> &'static str {
        match self {
            Self::Global => "HYP-global",
            Self::China => "HYP-cn",
        }
    }

    /// HoYoPlay's own list of current game versions (public, no sign-in).
    fn branches_url(self) -> &'static str {
        match self {
            Self::Global => {
                "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getGameBranches?launcher_id=VYTpXlbWo8"
            }
            Self::China => "https://hyp-api.mihoyo.com/hyp/hyp-connect/api/getGameBranches?launcher_id=jGHBHlcOq1",
        }
    }
}

/// Current version per game biz from a `getGameBranches` response. Honkai
/// Impact 3rd lists one branch per region under a single biz; a biz is left
/// out unless all its branches agree, since the regions can't be told apart.
pub fn latest_versions(body: &str) -> HashMap<String, String> {
    #[derive(Deserialize)]
    struct Response {
        data: Data,
    }
    #[derive(Deserialize)]
    struct Data {
        game_branches: Vec<Branch>,
    }
    #[derive(Deserialize)]
    struct Branch {
        game: Game,
        main: Option<Main>,
    }
    #[derive(Deserialize)]
    struct Game {
        biz: String,
    }
    #[derive(Deserialize)]
    struct Main {
        tag: String,
    }
    let Ok(response) = serde_json::from_str::<Response>(body) else { return HashMap::new() };
    let mut out: HashMap<String, Option<String>> = HashMap::new();
    for branch in response.data.game_branches {
        let Some(tag) = branch.main.map(|m| m.tag).filter(|t| !t.trim().is_empty()) else { continue };
        out.entry(branch.game.biz)
            .and_modify(|seen| {
                if seen.as_deref() != Some(tag.as_str()) {
                    *seen = None;
                }
            })
            .or_insert(Some(tag));
    }
    out.into_iter().filter_map(|(biz, tag)| Some((biz, tag?))).collect()
}

impl PlatformConnector for HoyoplayConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Hoyoplay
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
        self.editions().into_iter().find_map(|e| launcher_exe(&e)).map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        let mut dirs = Vec::new();
        for edition in self.editions() {
            if let Some(data) = &edition.data_dir {
                dirs.extend(generations(data).into_iter().map(|g| WatchDir::new(g.join("data"), &["dat"])));
            }
            if let Some(games) = edition.launcher_dir.as_ref().map(|d| d.join("games")).filter(|d| d.is_dir()) {
                dirs.push(WatchDir::new(games, &[]));
            }
        }
        dirs.retain(|w| w.dir.is_dir());
        dirs
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let mut discovery = Discovery::default();
        let mut seen_ids = HashSet::new();
        let mut seen_dirs = HashSet::new();
        for edition in self.editions() {
            let launcher = launcher_exe(&edition);
            // A standalone (bilibili) build can exist without the main launcher.
            if launcher.is_none() && edition.standalone_games.is_empty() {
                continue;
            }
            let mut found_standalone = false;
            for record in candidates(&edition, launcher.is_some(), &mut discovery.warnings) {
                let standalone = record.standalone;
                let Some(game) = record.into_game(edition.region, launcher.as_deref()) else { continue };
                let dir_key = game.install_dir.as_deref().map(dir_key);
                if seen_ids.contains(&game.platform_game_id) || dir_key.as_ref().is_some_and(|k| seen_dirs.contains(k))
                {
                    continue;
                }
                seen_ids.insert(game.platform_game_id.clone());
                seen_dirs.extend(dir_key);
                found_standalone |= standalone;
                discovery.games.push(game);
            }
            discovery.client_found |= launcher.is_some() || found_standalone;
        }
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title).then(a.platform_game_id.cmp(&b.platform_game_id)));
        Ok(discovery)
    }
}

impl HoyoplayConnector {
    fn editions(&self) -> Vec<Edition> {
        self.editions.clone().unwrap_or_else(default_editions)
    }
}

fn launcher_exe(edition: &Edition) -> Option<PathBuf> {
    edition.launcher_dir.as_ref().map(|d| d.join("launcher.exe")).filter(|p| p.is_file())
}

/// A game the launcher knows about, not yet checked against the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    biz: String,
    package: String,
    install: PathBuf,
    exe: Option<String>,
    shortcut_name: Option<String>,
    last_played: Option<i64>,
    /// From a standalone (bilibili) launcher rather than HoYoPlay itself.
    standalone: bool,
    /// HoYoPlay is (or was, when interrupted) downloading this game.
    downloading: bool,
}

impl Candidate {
    fn new(biz: &str, install: PathBuf) -> Self {
        Self {
            biz: biz.to_string(),
            package: String::new(),
            install,
            exe: None,
            shortcut_name: None,
            last_played: None,
            standalone: false,
            downloading: false,
        }
    }

    fn into_game(self, region: Region, launcher: Option<&Path>) -> Option<DiscoveredGame> {
        let known = known_game(&self.biz);
        let exe_name = self.exe.filter(|e| !e.is_empty()).or_else(|| known.map(|k| k.exe(region).to_string()))?;
        // Only a bare file name; a record must not point outside its folder.
        if exe_name.contains(['/', '\\']) || exe_name.contains("..") {
            return None;
        }
        let exe = self.install.join(&exe_name);
        if !exe.is_file() {
            return None;
        }
        let title = known
            .map(|k| k.title.to_string())
            .or(self.shortcut_name.filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| self.biz.clone());
        let id = if self.package.is_empty() { self.biz.clone() } else { format!("{}.{}", self.biz, self.package) };

        let mut game = DiscoveredGame::new(
            id,
            title,
            LaunchSpec::Exec { program: exe.clone(), args: Vec::new(), cwd: Some(self.install.clone()) },
        );
        let mut subtitle = Vec::new();
        if region == Region::China {
            subtitle.push("China".to_string());
        }
        if self.standalone {
            subtitle.push("bilibili".to_string());
        }
        if let Some(server) = package_label(&self.package) {
            subtitle.push(server.to_string());
        }
        game.subtitle = (!subtitle.is_empty()).then(|| subtitle.join(" · "));
        game.last_played = self.last_played.filter(|t| *t > 0);
        // Kernel anti-cheat can hide the game's path; its name is the fallback.
        game.process.dirs.push(self.install.clone());
        game.process.exes.push(exe);
        game.process.names.push(exe_name);
        game.install_dir = Some(self.install);
        // The command takes only a biz, so it can't pick one Honkai Impact 3rd
        // region; standalone builds are uninstalled from their own launcher.
        if let Some(launcher) = launcher.filter(|_| self.package.is_empty() && !self.standalone) {
            game.uninstall = Some(LaunchSpec::exec(launcher, [format!("--uninstall_game={}", self.biz)]));
        }
        let config = game.install_dir.as_deref().and_then(|d| std::fs::read_to_string(d.join("config.ini")).ok());
        let config = config.unwrap_or_default();
        let open = launcher.filter(|_| !self.standalone).map(|l| LaunchSpec::exec(l, [format!("--game={}", self.biz)]));
        if self.downloading || ini_value(&config, "downloading_mode").is_some() {
            game.update = Some(UpdateState { open: open.clone(), ..UpdateState::new(UpdateStatus::Downloading) });
        }
        // Standalone builds have their own version list (and launcher).
        if let Some(version) = ini_value(&config, "game_version").filter(|_| !self.standalone) {
            game.update_check = Some(UpdateCheck {
                installed_version: version.to_string(),
                feed: UpdateFeed::Hoyoplay { url: region.branches_url().into(), biz: self.biz.clone() },
                open,
            });
        }
        if let Some(page) = known.and_then(|k| k.page) {
            let art = vec![ArtRef::PageImage { page: page.into() }];
            game.art = ArtHints { cover: art.clone(), hero: art, logo: Vec::new() };
        }
        Some(game)
    }
}

/// Every place HoYoPlay records a game, most trustworthy first: the newest
/// launcher data, older data generations, the registry, then a folder scan.
fn candidates(edition: &Edition, has_launcher: bool, warnings: &mut Vec<String>) -> Vec<Candidate> {
    let standalone = edition
        .standalone_games
        .iter()
        .map(|(biz, dir)| Candidate { standalone: true, ..Candidate::new(biz, dir.clone()) });
    if !has_launcher {
        return standalone.collect();
    }
    let mut out = Vec::new();
    if let Some(data) = &edition.data_dir {
        for generation in generations(data) {
            let file = generation.join(r"data\gamedata.dat");
            let Ok(bytes) = std::fs::read(&file) else { continue };
            match mmkv::read_strings(&bytes) {
                Some(map) => {
                    let mut records: Vec<_> = map.values().flat_map(|json| parse_record(json)).collect();
                    records.sort_by(|a, b| (&a.biz, &a.package).cmp(&(&b.biz, &b.package)));
                    out.extend(records);
                }
                None => warnings.push(format!("{}: unrecognized format", file.display())),
            }
        }
    }
    out.extend(edition.registry_games.iter().map(|(biz, dir)| Candidate::new(biz, dir.clone())));
    if let Some(games) = edition.launcher_dir.as_ref().map(|d| d.join("games")) {
        out.extend(scan_game_folders(&games));
    }
    out.extend(standalone);
    out
}

/// `%AppData%\<company>\HYP\<major>_<minor>` folders, newest first.
fn generations(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(data_dir) else { return Vec::new() };
    let mut found: Vec<((u32, u32), PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (major, minor) = name.split_once('_')?;
            Some(((major.parse().ok()?, minor.parse().ok()?), e.path()))
        })
        .filter(|(_, p)| p.is_dir())
        .collect();
    found.sort_by_key(|(order, _)| std::cmp::Reverse(*order));
    found.into_iter().map(|(_, p)| p).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    game_biz: String,
    #[serde(default)]
    package_name: String,
    #[serde(default)]
    install_path: String,
    /// Set once the game is fully installed; `installPath` may be a default.
    #[serde(default)]
    persistent_install_path: String,
    #[serde(default)]
    game_install_status: InstallStatus,
    #[serde(default)]
    game_shortcut_name: Option<String>,
    #[serde(default)]
    play_status: PlayStatus,
    #[serde(default)]
    downloading: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct InstallStatus {
    #[serde(default)]
    game_exe_name: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PlayStatus {
    #[serde(default)]
    last_play_time: String,
}

/// One candidate per recorded folder, `persistentInstallPath` first.
fn parse_record(json: &str) -> Vec<Candidate> {
    let Ok(r) = serde_json::from_str::<Record>(json) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in [&r.persistent_install_path, &r.install_path].into_iter().filter_map(|p| clean_path(p)) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.into_iter()
        .map(|install| Candidate {
            package: r.package_name.clone(),
            exe: Some(r.game_install_status.game_exe_name.clone()).filter(|s| !s.is_empty()),
            shortcut_name: r.game_shortcut_name.clone(),
            last_played: r.play_status.last_play_time.trim().parse().ok(),
            downloading: r.downloading,
            ..Candidate::new(&r.game_biz, install)
        })
        .collect()
}

/// HoYoPlay sometimes stores paths with every backslash doubled
/// (`D:\\Star Rail Games`) or with forward slashes.
fn clean_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim().trim_matches('"');
    if raw.is_empty() {
        return None;
    }
    let unc = raw.starts_with(r"\\") && !raw.starts_with(r"\\\");
    let mut out = String::with_capacity(raw.len());
    if unc {
        out.push_str(r"\\");
    }
    for ch in raw[if unc { 2 } else { 0 }..].chars() {
        let ch = if ch == '/' { '\\' } else { ch };
        if ch == '\\' && out.ends_with('\\') && out.len() > if unc { 2 } else { 0 } {
            continue;
        }
        out.push(ch);
    }
    let trimmed = out.trim_end_matches('\\');
    // Keep the separator of a drive root ("D:\").
    Some(PathBuf::from(if trimmed.ends_with(':') { out.as_str() } else { trimmed }))
}

/// Game folders under `<launcher>\games`, identified by their `config.ini`.
fn scan_game_folders(games_dir: &Path) -> Vec<Candidate> {
    let Ok(entries) = std::fs::read_dir(games_dir) else { return Vec::new() };
    let mut out: Vec<Candidate> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path().join("config.ini")).ok()?;
            Some(Candidate::new(&config_game_biz(&text)?, e.path()))
        })
        .collect();
    out.sort_by(|a, b| a.install.cmp(&b.install));
    out
}

/// A non-empty `key=value` from a game folder's `config.ini`.
fn ini_value<'a>(ini: &'a str, key: &str) -> Option<&'a str> {
    ini.lines()
        .find_map(|l| l.trim().strip_prefix(key)?.trim_start().strip_prefix('='))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// The game biz from a game folder's `config.ini`, whose `uapc` line is JSON
/// keyed by biz: `uapc={"hkrpg_global":{"uapc":"..."},"hyp":{"uapc":"..."}}`.
fn config_game_biz(ini: &str) -> Option<String> {
    let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(ini_value(ini, "uapc")?).ok()?;
    map.keys().find(|k| k.as_str() != "hyp" && known_game(k).is_some()).cloned()
}

struct KnownGame {
    title: &'static str,
    exe_global: &'static str,
    exe_china: &'static str,
    /// Official page whose share image is large enough for artwork.
    page: Option<&'static str>,
}

impl KnownGame {
    fn exe(&self, region: Region) -> &'static str {
        match region {
            Region::Global => self.exe_global,
            Region::China => self.exe_china,
        }
    }
}

/// Games by biz prefix (`hk4e_global`, `hk4e_cn`...). Exe names and pages
/// per HoYoPlay's own game configs (`getGameConfigs`).
fn known_game(biz: &str) -> Option<&'static KnownGame> {
    const fn game(
        title: &'static str,
        exe_global: &'static str,
        exe_china: &'static str,
        page: Option<&'static str>,
    ) -> KnownGame {
        KnownGame { title, exe_global, exe_china, page }
    }
    const GAMES: [(&str, KnownGame); 6] = [
        ("hk4e", game("Genshin Impact", "GenshinImpact.exe", "YuanShen.exe", Some("https://genshin.hoyoverse.com/"))),
        ("hkrpg", game("Honkai: Star Rail", "StarRail.exe", "StarRail.exe", Some("https://hsr.hoyoverse.com/en-us/"))),
        (
            "nap",
            game(
                "Zenless Zone Zero",
                "ZenlessZoneZero.exe",
                "ZenlessZoneZero.exe",
                Some("https://zenless.hoyoverse.com/en-us/"),
            ),
        ),
        // Its site shares no image; it is on Steam, which the library falls back to.
        ("bh3", game("Honkai Impact 3rd", "BH3.exe", "BH3.exe", None)),
        ("hyg", game("Petit Planet", "PetitPlanet.exe", "PetitPlanet.exe", None)),
        ("abc", game("Honkai: Nexus Anima", "NexusAnima.exe", "NexusAnima.exe", None)),
    ];
    let prefix = biz.split('_').next()?;
    GAMES.iter().find(|(p, _)| *p == prefix).map(|(_, g)| g)
}

/// Honkai Impact 3rd ships one client per server region.
fn package_label(package: &str) -> Option<&'static str> {
    Some(match package {
        "glb_official" => "Global",
        "overseas_official" => "SEA",
        "asia_official" => "TW/HK/MO",
        "jp_official" => "Japan",
        "kr_official" => "Korea",
        _ => return None,
    })
}

/// Comparable form of a folder path (case-insensitive on Windows).
fn dir_key(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase()
}

#[cfg(windows)]
fn default_editions() -> Vec<Edition> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let mut out = Vec::new();
    for region in Region::ALL {
        let data_dir = appdata.as_ref().map(|a| a.join(region.company()).join("HYP")).filter(|d| d.is_dir());
        let hyp = RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!(r"Software\{}\HYP", region.company())).ok();
        let mut gens: Vec<String> = hyp.as_ref().map(|k| k.enum_keys().flatten().collect()).unwrap_or_default();
        gens.sort_by_key(|g| std::cmp::Reverse(generation_order(g)));

        let mut launcher_dir = None;
        let mut registry_games = Vec::new();
        for name in gens.iter().filter(|g| !g.eq_ignore_ascii_case("standalone")) {
            let Some(gen_key) = hyp.as_ref().and_then(|k| k.open_subkey(name).ok()) else { continue };
            if launcher_dir.is_none() {
                launcher_dir = gen_key
                    .get_value::<String, _>("InstallPath")
                    .ok()
                    .and_then(|p| clean_path(&p))
                    .filter(|d| d.join("launcher.exe").is_file());
            }
            for biz in gen_key.enum_keys().flatten() {
                let path =
                    gen_key.open_subkey(&biz).ok().and_then(|k| k.get_value::<String, _>("GameInstallPath").ok());
                if let Some(dir) = path.as_deref().and_then(clean_path) {
                    registry_games.push((biz, dir));
                }
            }
        }
        let launcher_dir = launcher_dir.or_else(|| {
            ugl_core::util::protocol_handler_exe(region.protocol())
                .filter(|exe| exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("launcher.exe")))
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
        });
        // Global standalone builds (Epic, Google Play Games) lay games out
        // differently and are listed by their own store; only bilibili's are read.
        let mut standalone_games = Vec::new();
        if region == Region::China
            && let Some(key) = hyp.as_ref().and_then(|k| k.open_subkey("standalone").ok())
        {
            collect_standalone(&key, None, 0, &mut standalone_games);
        }
        if launcher_dir.is_some() || data_dir.is_some() || !standalone_games.is_empty() {
            out.push(Edition { region, launcher_dir, data_dir, registry_games, standalone_games });
        }
    }
    out
}

/// Standalone launchers record each game at
/// `standalone\<version>\<biz>\<launcher id>\<biz>` with `GameInstallPath`.
#[cfg(windows)]
fn collect_standalone(key: &winreg::RegKey, name: Option<&str>, depth: u8, out: &mut Vec<(String, PathBuf)>) {
    if let Some(dir) = key.get_value::<String, _>("GameInstallPath").ok().as_deref().and_then(clean_path) {
        let biz = key.get_value::<String, _>("GameBiz").ok().filter(|b| known_game(b).is_some());
        if let Some(biz) = biz.or_else(|| name.filter(|n| known_game(n).is_some()).map(str::to_string)) {
            out.push((biz, dir));
        }
    }
    if depth >= 4 {
        return;
    }
    for sub in key.enum_keys().flatten() {
        if let Ok(child) = key.open_subkey(&sub) {
            collect_standalone(&child, Some(&sub), depth + 1, out);
        }
    }
}

#[cfg(not(windows))]
fn default_editions() -> Vec<Edition> {
    Vec::new()
}

#[cfg(windows)]
fn generation_order(name: &str) -> (u32, u32) {
    name.split_once('_').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).unwrap_or((0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(biz: &str, package: &str, path: &str, exe: &str) -> String {
        serde_json::json!({
            "gameBiz": biz,
            "packageName": package,
            "installPath": path,
            "gameInstallStatus": { "gameExeName": exe },
            "gameShortcutName": "Shortcut Name",
            "playStatus": { "installTime": "1758147863", "lastPlayTime": "1792106904" },
        })
        .to_string()
    }

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("ugl-hoyoplay-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&root).ok();
            std::fs::create_dir_all(root.join("HoYoPlay")).unwrap();
            std::fs::write(root.join(r"HoYoPlay\launcher.exe"), b"").unwrap();
            Self { root }
        }

        fn game(&self, rel: &str, exe: &str) -> PathBuf {
            let dir = self.root.join(rel);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(exe), b"").unwrap();
            dir
        }

        fn gamedata(&self, generation: &str, pairs: &[(&str, &str)]) {
            let dir = self.root.join("HYP").join(generation).join("data");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("gamedata.dat"), mmkv::encode(pairs)).unwrap();
        }

        fn connector(&self, region: Region) -> HoyoplayConnector {
            HoyoplayConnector {
                editions: Some(vec![Edition {
                    region,
                    launcher_dir: Some(self.root.join("HoYoPlay")),
                    data_dir: Some(self.root.join("HYP")),
                    registry_games: Vec::new(),
                    standalone_games: Vec::new(),
                }]),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.root).ok();
        }
    }

    #[test]
    fn reads_installed_games_and_skips_prefilled_paths() {
        let fx = Fixture::new("installed");
        let hsr = fx.game(r"HoYoPlay\games\Star Rail Games", "StarRail.exe");
        let doubled = hsr.to_string_lossy().replace('\\', r"\\");
        let stale = record("hkrpg_global", "", r"D:\\Old Place", "StarRail.exe");
        let current = record("hkrpg_global", "", &doubled, "StarRail.exe");
        let genshin =
            record("hk4e_global", "", &fx.root.join("Genshin Impact game").to_string_lossy(), "GenshinImpact.exe");
        fx.gamedata("1_1", &[("hkrpg_global", &stale), ("hkrpg_global", &current), ("hk4e_global", &genshin)]);

        let found = fx.connector(Region::Global).discover_installed().unwrap();
        assert!(found.client_found);
        assert_eq!(found.games.len(), 1, "{:?}", found.games);
        let g = &found.games[0];
        assert_eq!(g.platform_game_id, "hkrpg_global");
        assert_eq!(g.title, "Honkai: Star Rail");
        assert_eq!(g.install_dir.as_deref(), Some(hsr.as_path()));
        assert_eq!(g.last_played, Some(1792106904));
        assert_eq!(g.process.names, ["StarRail.exe"]);
        let LaunchSpec::Exec { program, cwd, .. } = &g.launch else { panic!() };
        assert_eq!(program, &hsr.join("StarRail.exe"));
        assert_eq!(cwd.as_deref(), Some(hsr.as_path()));
    }

    #[test]
    fn newest_generation_wins_and_packages_are_separate_games() {
        let fx = Fixture::new("generations");
        let glb = fx.game("Honkai Impact 3rd game", "BH3.exe");
        let sea = fx.game("Honkai Impact 3 game", "BH3.exe");
        let moved = fx.game("moved", "BH3.exe");
        fx.gamedata(
            "1_0",
            &[("bh3_globalglb_official", &record("bh3_global", "glb_official", &glb.to_string_lossy(), "BH3.exe"))],
        );
        fx.gamedata(
            "1_1",
            &[
                ("bh3_globalglb_official", &record("bh3_global", "glb_official", &moved.to_string_lossy(), "BH3.exe")),
                (
                    "bh3_globaloverseas_official",
                    &record("bh3_global", "overseas_official", &sea.to_string_lossy(), "BH3.exe"),
                ),
            ],
        );
        let found = fx.connector(Region::Global).discover_installed().unwrap();
        let ids: Vec<_> = found.games.iter().map(|g| (g.platform_game_id.as_str(), g.subtitle.as_deref())).collect();
        assert_eq!(ids, [("bh3_global.glb_official", Some("Global")), ("bh3_global.overseas_official", Some("SEA"))]);
        assert_eq!(found.games[0].install_dir.as_deref(), Some(moved.as_path()));
    }

    #[test]
    fn folder_scan_finds_games_missing_from_launcher_data() {
        let fx = Fixture::new("scan");
        let zzz = fx.game(r"HoYoPlay\games\ZenlessZoneZero Game", "ZenlessZoneZero.exe");
        std::fs::write(
            zzz.join("config.ini"),
            "[General]\r\ngame_version=2.4.0\r\nuapc={\"nap_global\":{\"uapc\":\"x_\"},\"hyp\":{\"uapc\":\"x_\"}}\r\n",
        )
        .unwrap();
        // A folder without a recognizable config is ignored.
        fx.game(r"HoYoPlay\games\Something Else", "Game.exe");
        let found = fx.connector(Region::Global).discover_installed().unwrap();
        assert_eq!(found.games.len(), 1);
        assert_eq!(found.games[0].title, "Zenless Zone Zero");
        assert_eq!(found.games[0].platform_game_id, "nap_global");
    }

    #[test]
    fn china_edition_uses_china_exe_names() {
        let fx = Fixture::new("cn");
        let ys = fx.game(r"HoYoPlay\games\Genshin Impact Game", "YuanShen.exe");
        let rec = serde_json::json!({ "gameBiz": "hk4e_cn", "installPath": ys }).to_string();
        fx.gamedata("1_1", &[("hk4e_cn", &rec)]);
        let found = fx.connector(Region::China).discover_installed().unwrap();
        assert_eq!(found.games.len(), 1);
        assert_eq!(found.games[0].subtitle.as_deref(), Some("China"));
        assert_eq!(found.games[0].process.names, ["YuanShen.exe"]);
    }

    #[test]
    fn no_launcher_means_no_client() {
        let fx = Fixture::new("none");
        std::fs::remove_file(fx.root.join(r"HoYoPlay\launcher.exe")).unwrap();
        let found = fx.connector(Region::Global).discover_installed().unwrap();
        assert!(!found.client_found);
        assert!(found.games.is_empty());
    }

    #[test]
    fn cleans_paths() {
        assert_eq!(clean_path(r"D:\\\\Star Rail Games"), Some(PathBuf::from(r"D:\Star Rail Games")));
        assert_eq!(clean_path("D:/HoYoPlay/"), Some(PathBuf::from(r"D:\HoYoPlay")));
        assert_eq!(clean_path(r"D:\"), Some(PathBuf::from(r"D:\")));
        assert_eq!(clean_path(r"\\nas\games\\x"), Some(PathBuf::from(r"\\nas\games\x")));
        assert_eq!(clean_path("  "), None);
    }

    #[test]
    fn rejects_exe_names_with_paths() {
        let c = Candidate { exe: Some(r"..\evil.exe".into()), ..Candidate::new("hk4e_global", std::env::temp_dir()) };
        assert!(c.into_game(Region::Global, None).is_none());
    }

    #[test]
    fn uninstalls_through_hoyoplay_except_regional_packages() {
        let fx = Fixture::new("uninstall");
        let zzz = fx.game("ZenlessZoneZero Game", "ZenlessZoneZero.exe");
        let hi3 = fx.game("Houkai3rd game", "BH3.exe");
        fx.gamedata(
            "1_1",
            &[
                ("nap_global", &record("nap_global", "", &zzz.to_string_lossy(), "ZenlessZoneZero.exe")),
                ("bh3_globaljp_official", &record("bh3_global", "jp_official", &hi3.to_string_lossy(), "BH3.exe")),
            ],
        );
        let found = fx.connector(Region::Global).discover_installed().unwrap();
        let launcher = fx.root.join(r"HoYoPlay\launcher.exe");
        let by_id = |id: &str| found.games.iter().find(|g| g.platform_game_id == id).unwrap();
        assert_eq!(by_id("nap_global").uninstall, Some(LaunchSpec::exec(&launcher, ["--uninstall_game=nap_global"])));
        assert_eq!(by_id("bh3_global.jp_official").uninstall, None);
        assert_eq!(by_id("bh3_global.jp_official").subtitle.as_deref(), Some("Japan"));
    }

    #[test]
    fn persistent_install_path_wins() {
        let fx = Fixture::new("persistent");
        let real = fx.game("Real", "NexusAnima.exe");
        let decoy = fx.game("Decoy", "NexusAnima.exe");
        let rec = serde_json::json!({
            "gameBiz": "abc_global",
            "installPath": decoy,
            "persistentInstallPath": real,
            "gameInstallStatus": { "gameExeName": "NexusAnima.exe" },
        })
        .to_string();
        fx.gamedata("1_1", &[("abc_global", &rec)]);
        let found = fx.connector(Region::Global).discover_installed().unwrap();
        assert_eq!(found.games.len(), 1);
        assert_eq!(found.games[0].title, "Honkai: Nexus Anima");
        assert_eq!(found.games[0].install_dir.as_deref(), Some(real.as_path()));
    }

    #[test]
    fn bilibili_builds_work_without_the_main_launcher() {
        let fx = Fixture::new("bilibili");
        let hsr = fx.game("Star Rail bilibili", "StarRail.exe");
        let connector = HoyoplayConnector {
            editions: Some(vec![Edition {
                region: Region::China,
                launcher_dir: None,
                data_dir: None,
                registry_games: Vec::new(),
                standalone_games: vec![("hkrpg_cn".into(), hsr.clone()), ("nap_cn".into(), fx.root.join("missing"))],
            }]),
        };
        let found = connector.discover_installed().unwrap();
        assert!(found.client_found);
        assert_eq!(found.games.len(), 1);
        let g = &found.games[0];
        assert_eq!(g.platform_game_id, "hkrpg_cn");
        assert_eq!(g.subtitle.as_deref(), Some("China · bilibili"));
        assert_eq!(g.uninstall, None);
    }

    #[test]
    fn reports_installed_version_and_running_updates() {
        let fx = Fixture::new("updates");
        let hsr = fx.game(r"HoYoPlay\games\Star Rail Games", "StarRail.exe");
        std::fs::write(hsr.join("config.ini"), "[General]\r\ngame_version=4.7.0\r\ndownloading_mode=\r\n").unwrap();
        let mut rec: serde_json::Value =
            serde_json::from_str(&record("hkrpg_global", "", &hsr.to_string_lossy(), "StarRail.exe")).unwrap();
        fx.gamedata("1_1", &[("hkrpg_global", &rec.to_string())]);
        let open = LaunchSpec::exec(fx.root.join(r"HoYoPlay\launcher.exe"), ["--game=hkrpg_global"]);

        let g = fx.connector(Region::Global).discover_installed().unwrap().games.remove(0);
        assert_eq!(g.update, None);
        let check = g.update_check.unwrap();
        assert_eq!(check.installed_version, "4.7.0");
        assert_eq!(check.open, Some(open.clone()));
        let UpdateFeed::Hoyoplay { url, biz } = check.feed;
        assert_eq!(biz, "hkrpg_global");
        assert!(url.contains("getGameBranches") && url.contains("launcher_id=VYTpXlbWo8"));

        // HoYoPlay patching the game: its flag, or the game's own downloading_mode.
        rec["downloading"] = true.into();
        fx.gamedata("1_1", &[("hkrpg_global", &rec.to_string())]);
        let g = fx.connector(Region::Global).discover_installed().unwrap().games.remove(0);
        assert_eq!(g.update, Some(UpdateState { open: Some(open), ..UpdateState::new(UpdateStatus::Downloading) }));
        rec["downloading"] = false.into();
        fx.gamedata("1_1", &[("hkrpg_global", &rec.to_string())]);
        std::fs::write(hsr.join("config.ini"), "[General]\r\ngame_version=4.7.0\r\ndownloading_mode=ldiff\r\n")
            .unwrap();
        let g = fx.connector(Region::Global).discover_installed().unwrap().games.remove(0);
        assert_eq!(g.update.map(|u| u.status), Some(UpdateStatus::Downloading));
    }

    #[test]
    fn reads_current_versions_from_branches() {
        let branch = |biz: &str, tag: &str| serde_json::json!({ "game": { "id": "x", "biz": biz }, "main": { "tag": tag, "diff_tags": [] } });
        let body = serde_json::json!({ "retcode": 0, "data": { "game_branches": [
            branch("hkrpg_global", "4.8.0"),
            branch("bh3_global", "9.1.0"), branch("bh3_global", "9.1.0"),
            branch("hk4e_global", "7.3.0"), branch("hk4e_global", "7.2.0"),
            { "game": { "id": "y", "biz": "nap_global" }, "main": null },
        ]}})
        .to_string();
        let versions = latest_versions(&body);
        assert_eq!(versions.get("hkrpg_global").map(String::as_str), Some("4.8.0"));
        assert_eq!(versions.get("bh3_global").map(String::as_str), Some("9.1.0"), "regions agree");
        assert!(!versions.contains_key("hk4e_global"), "regions disagree");
        assert!(!versions.contains_key("nap_global"));
        assert!(latest_versions("not json").is_empty());
        assert!(latest_versions(r#"{"retcode":-1,"data":null}"#).is_empty());
    }

    #[test]
    fn standalone_builds_get_no_online_check() {
        let fx = Fixture::new("standalone-check");
        let hsr = fx.game("Star Rail bilibili", "StarRail.exe");
        std::fs::write(hsr.join("config.ini"), "game_version=4.7.0\n").unwrap();
        let connector = HoyoplayConnector {
            editions: Some(vec![Edition {
                region: Region::China,
                launcher_dir: None,
                data_dir: None,
                registry_games: Vec::new(),
                standalone_games: vec![("hkrpg_cn".into(), hsr)],
            }]),
        };
        let g = connector.discover_installed().unwrap().games.remove(0);
        assert_eq!(g.update_check, None);
    }
}
