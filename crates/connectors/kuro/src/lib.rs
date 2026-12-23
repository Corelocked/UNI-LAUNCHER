//! Kuro Games connector: Wuthering Waves (global, Google and China editions)
//! and Punishing: Gray Raven, as installed by Kuro's official launcher.
//!
//! * Launcher: each Kuro launcher install serves exactly one game and region.
//!   Its 32-bit installer registers `KRInstall <name>` in Windows'
//!   installed-apps list (usually under `WOW6432Node`): `Wuthering Waves
//!   Overseas` (global), `Wuthering Waves Overseas Google`, `Wuthering Waves`
//!   (China, shown as 鸣潮) and `PGR Overseas`. `InstallPath` is the launcher
//!   root with `launcher.exe`; the game lives in `<root>\Wuthering Waves Game`
//!   (or `Punishing Gray Raven Game`).
//! * Installs: tools disagree on what the registry paths point at and they go
//!   stale when the user moves the game, so `<path>`, `<path>\<game folder>`
//!   and `<parent>\<game folder>` are all probed, and a folder only counts when
//!   the game exe exists there. `%AppData%\KRLauncher\[G<id>\]C<appId>\
//!   kr_starter_game.json` (`path`) and the default `%ProgramFiles%` roots are
//!   fallbacks. The region comes from `appId` in the game's
//!   `launcherDownloadConfig.json` (the China and Bilibili launchers can share
//!   one folder), then from where the folder was found, then from the bundled
//!   SDK folder; a clue naming the other game is ignored, since the exe on disk
//!   is what proves the game. Steam and Epic copies (launcher included) are
//!   left to their own connectors.
//! * Launch: the game exe directly, from the game folder. No launcher argument
//!   is known to start a game, and the launcher's own Play button runs exactly
//!   `Wuthering Waves.exe -krqlv=<tier>` (WuWa 3.7+ refuses to start without
//!   the lowercase quality tier of an installed pack); `PGR.exe` takes no
//!   arguments. Both WuWa exes require admin, so Windows shows a UAC prompt.
//!   While the launcher is moving or repairing the game, the launcher opens
//!   instead.
//! * Uninstall: the registered `uninst.exe`, which removes the launcher
//!   together with its one game.
//!
//! Read-only: never writes launcher or game files, never reads the account
//! caches in `%AppData%\KR_*` and never touches the ACE anti-cheat.

use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::util::split_command_line;
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct KuroConnector {
    /// Override for what the registry and file system report (tests).
    pub sources: Option<Sources>,
}

/// Places that record Kuro installs on this PC.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    /// `KRInstall *` installed-apps entries.
    pub entries: Vec<KrEntry>,
    /// `%AppData%\KRLauncher`.
    pub launcher_data: Option<PathBuf>,
    /// Default launcher roots, probed last.
    pub default_roots: Vec<PathBuf>,
}

/// One `KRInstall <name>` installed-apps entry.
#[derive(Debug, Clone, Default)]
pub struct KrEntry {
    /// The registry subkey name, e.g. `KRInstall Wuthering Waves Overseas`.
    pub key: String,
    /// `InstallPath`, `InstallLocation`, `LauncherPath` and `DisplayIcon`, in
    /// that order; each may be a folder or an exe path.
    pub paths: Vec<String>,
    /// `"<root>\uninst.exe"`; its folder is also probed, last.
    pub uninstall_string: Option<String>,
}

impl PlatformConnector for KuroConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Kuro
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
        self.scan().launchers.into_iter().next().map(ClientApp::Exe)
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        let scan = self.scan();
        let mut dirs = Vec::new();
        if let Some(data) = &scan.launcher_data {
            dirs.push(WatchDir::new(data, &[]));
        }
        dirs.extend(scan.starter_dirs.into_iter().map(|d| WatchDir::new(d, &["json"])));
        for game in &scan.discovery.games {
            let Some(dir) = &game.install_dir else { continue };
            dirs.push(WatchDir::new(dir, &["json"]));
            // The launcher root sees the game folder being created or deleted.
            dirs.extend(dir.parent().map(|root| WatchDir::new(root, &[])));
        }
        let mut seen = HashSet::new();
        dirs.retain(|w| w.dir.is_dir() && seen.insert(dir_key(&w.dir)));
        dirs
    }

    fn discover_installed(&self) -> Result<Discovery> {
        Ok(self.scan().discovery)
    }
}

impl KuroConnector {
    fn scan(&self) -> Scan {
        scan(&self.sources.clone().unwrap_or_else(default_sources))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Game {
    WutheringWaves,
    PunishingGrayRaven,
}

impl Game {
    const ALL: [Game; 2] = [Game::WutheringWaves, Game::PunishingGrayRaven];

    fn title(self) -> &'static str {
        match self {
            Self::WutheringWaves => "Wuthering Waves",
            Self::PunishingGrayRaven => "Punishing: Gray Raven",
        }
    }

    /// The game folder inside a launcher root.
    fn folder(self) -> &'static str {
        match self {
            Self::WutheringWaves => "Wuthering Waves Game",
            Self::PunishingGrayRaven => "Punishing Gray Raven Game",
        }
    }

    fn exe(self) -> &'static str {
        match self {
            Self::WutheringWaves => "Wuthering Waves.exe",
            Self::PunishingGrayRaven => "PGR.exe",
        }
    }
}

/// A game and the launcher edition (region/channel) it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Variant {
    WuwaGlobal,
    WuwaGoogle,
    WuwaChina,
    WuwaBilibili,
    PgrGlobal,
    PgrTaiwan,
    PgrChina,
    PgrBilibili,
}

impl Variant {
    /// From the `appId` (resource id) the launcher records for a game.
    fn from_app_id(id: &str) -> Option<Self> {
        Some(match id.trim() {
            "50004" => Self::WuwaGlobal,
            "10003" => Self::WuwaChina,
            "10004" => Self::WuwaBilibili,
            "50015" => Self::PgrGlobal,
            "50016" => Self::PgrTaiwan,
            "10012" => Self::PgrChina,
            "10011" => Self::PgrBilibili,
            _ => return None,
        })
    }

    /// From a known `KRInstall <name>` installed-apps key.
    fn from_key(key: &str) -> Option<Self> {
        Some(match key.trim().to_ascii_lowercase().as_str() {
            "krinstall wuthering waves overseas" => Self::WuwaGlobal,
            "krinstall wuthering waves overseas google" => Self::WuwaGoogle,
            "krinstall wuthering waves" => Self::WuwaChina,
            "krinstall pgr overseas" => Self::PgrGlobal,
            _ => return None,
        })
    }

    fn game(self) -> Game {
        match self {
            Self::WuwaGlobal | Self::WuwaGoogle | Self::WuwaChina | Self::WuwaBilibili => Game::WutheringWaves,
            Self::PgrGlobal | Self::PgrTaiwan | Self::PgrChina | Self::PgrBilibili => Game::PunishingGrayRaven,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::WuwaGlobal => "wuwa_global",
            Self::WuwaGoogle => "wuwa_google",
            Self::WuwaChina => "wuwa_cn",
            Self::WuwaBilibili => "wuwa_bilibili",
            Self::PgrGlobal => "pgr_global",
            Self::PgrTaiwan => "pgr_tw",
            Self::PgrChina => "pgr_cn",
            Self::PgrBilibili => "pgr_bilibili",
        }
    }

    fn subtitle(self) -> Option<&'static str> {
        match self {
            Self::WuwaGlobal | Self::PgrGlobal => None,
            Self::WuwaGoogle => Some("Google"),
            Self::WuwaChina | Self::PgrChina => Some("China"),
            Self::WuwaBilibili | Self::PgrBilibili => Some("China · bilibili"),
            Self::PgrTaiwan => Some("Taiwan"),
        }
    }
}

/// Somewhere a game may be installed, not yet checked against the disk.
struct Lead {
    paths: Vec<PathBuf>,
    hint: Option<Variant>,
    uninstall: Option<String>,
}

#[derive(Default)]
struct Scan {
    discovery: Discovery,
    /// Launcher executables found, most trustworthy first.
    launchers: Vec<PathBuf>,
    launcher_data: Option<PathBuf>,
    /// Folders holding a `kr_starter_game.json`.
    starter_dirs: Vec<PathBuf>,
}

fn scan(sources: &Sources) -> Scan {
    let mut scan = Scan { launcher_data: sources.launcher_data.clone(), ..Default::default() };
    let mut leads: Vec<Lead> = sources
        .entries
        .iter()
        .map(|e| Lead {
            paths: e.paths.iter().chain(&e.uninstall_string).filter_map(|p| path_value(p)).collect(),
            hint: Variant::from_key(&e.key),
            uninstall: e.uninstall_string.clone(),
        })
        .collect();
    if let Some(data) = &sources.launcher_data {
        for file in starter_files(data) {
            scan.starter_dirs.extend(file.parent().map(Path::to_path_buf));
            match starter_path(&file) {
                Some(path) => leads.push(Lead { paths: vec![path], hint: channel_hint(&file), uninstall: None }),
                None => scan.discovery.warnings.push(format!("{}: no game path", file.display())),
            }
        }
    }
    leads.extend(sources.default_roots.iter().map(|r| Lead { paths: vec![r.clone()], hint: None, uninstall: None }));
    // Store copies ship launcher.exe too; neither the game nor that launcher is ours.
    for lead in &mut leads {
        lead.paths.retain(|p| !store_managed(p));
    }

    let mut seen_ids = HashSet::new();
    let mut seen_dirs = HashSet::new();
    for lead in &leads {
        let launchers = lead.paths.iter().map(|p| p.join("launcher.exe")).filter(|p| p.is_file());
        scan.launchers.extend(launchers);
        let Some(game) = lead_game(lead) else { continue };
        let dir = game.install_dir.as_deref().map(dir_key);
        if seen_ids.contains(&game.platform_game_id) || dir.as_ref().is_some_and(|d| seen_dirs.contains(d)) {
            continue;
        }
        let root_launcher = game.install_dir.as_deref().and_then(launcher_for);
        scan.launchers.extend(root_launcher);
        seen_ids.insert(game.platform_game_id.clone());
        seen_dirs.extend(dir);
        scan.discovery.games.push(game);
    }
    let mut seen_launchers = HashSet::new();
    scan.launchers.retain(|l| seen_launchers.insert(dir_key(l)));
    scan.discovery.client_found = !scan.launchers.is_empty() || !scan.discovery.games.is_empty();
    scan.discovery.games.sort_by(|a, b| a.title.cmp(&b.title).then(a.platform_game_id.cmp(&b.platform_game_id)));
    scan
}

fn lead_game(lead: &Lead) -> Option<DiscoveredGame> {
    let (dir, game) = find_game_dir(&lead.paths, lead.hint.map(Variant::game))?;
    let record = read_record(&dir);
    let variant = classify(&dir, game, &record, lead.hint);
    let exe = dir.join(game.exe());

    let launch = match launcher_for(&dir) {
        // Starting the game mid-move or mid-repair would break it.
        Some(launcher) if record.busy => LaunchSpec::exec(launcher, Vec::<String>::new()),
        _ => {
            let args = match game {
                Game::WutheringWaves => vec![format!("-krqlv={}", quality_tier(&dir, &record.bundles))],
                Game::PunishingGrayRaven => Vec::new(),
            };
            LaunchSpec::Exec { program: exe.clone(), args, cwd: Some(dir.clone()) }
        }
    };
    let mut out = DiscoveredGame::new(variant.id(), game.title(), launch);
    out.subtitle = variant.subtitle().map(str::to_string);
    out.uninstall = lead.uninstall.as_deref().and_then(|cmd| uninstall_spec(cmd, &dir));
    // ACE (kernel anti-cheat) can hide the game's path; its names are the fallback.
    out.process.dirs.push(dir.clone());
    out.process.exes.push(exe);
    out.process.names.push(game.exe().to_string());
    if game == Game::WutheringWaves {
        // `Wuthering Waves.exe` only bootstraps the real Unreal process.
        out.process.exes.push(dir.join(WUWA_CLIENT_REL));
        out.process.names.insert(0, "Client-Win64-Shipping.exe".to_string());
        // Steam's store art (app 3513350) is high-res for every slot.
        let steam = ArtRef::SteamStore { appid: 3513350 };
        let page = ArtRef::PageImage { page: "https://wutheringwaves.kurogames.com/".into() };
        out.art =
            ArtHints { cover: vec![steam.clone(), page.clone()], hero: vec![steam.clone(), page], logo: vec![steam] };
    }
    out.install_dir = Some(dir);
    Some(out)
}

const WUWA_CLIENT_REL: &str = r"Client\Binaries\Win64\Client-Win64-Shipping.exe";

/// The first folder holding a game exe among `<path>`, `<path>\<game folder>`
/// and `<parent of path>\<game folder>`. The hinted game is probed first but
/// never exclusively: hints come from folder names that are not reliable.
fn find_game_dir(paths: &[PathBuf], prefer: Option<Game>) -> Option<(PathBuf, Game)> {
    let mut games = Game::ALL;
    games.sort_by_key(|&g| Some(g) != prefer);
    for path in paths {
        for game in games {
            let candidates =
                [Some(path.clone()), Some(path.join(game.folder())), path.parent().map(|p| p.join(game.folder()))];
            if let Some(dir) = candidates.into_iter().flatten().find(|d| d.join(game.exe()).is_file()) {
                return Some((dir, game));
            }
        }
    }
    None
}

/// The game's edition: its recorded `appId` wins (one folder can be switched
/// between the China and Bilibili launchers), then where it was found, then
/// which Kuro SDK ships with it. Clues naming the other game are skipped: PGR's
/// global launcher has WuWa's appId 50004 and channel folders vary.
fn classify(dir: &Path, game: Game, record: &Record, hint: Option<Variant>) -> Variant {
    let of_game = |v: Option<Variant>| v.filter(|v| v.game() == game);
    match (of_game(record.app_id.as_deref().and_then(Variant::from_app_id)), of_game(hint)) {
        // The Google build records the global appId; only its registry key tells it apart.
        (Some(Variant::WuwaGlobal), Some(Variant::WuwaGoogle)) => Variant::WuwaGoogle,
        (Some(v), _) | (None, Some(v)) => v,
        (None, None) => match game {
            Game::WutheringWaves if dir.join(r"Client\Binaries\Win64\ThirdParty\KrPcSdk_Mainland").is_dir() => {
                Variant::WuwaChina
            }
            Game::WutheringWaves => Variant::WuwaGlobal,
            Game::PunishingGrayRaven => Variant::PgrGlobal,
        },
    }
}

/// What the launcher's `launcherDownloadConfig.json` says about a game folder.
#[derive(Debug, Default)]
struct Record {
    app_id: Option<String>,
    /// `state` is `moving` or `repairing` while the launcher works on the
    /// folder; other values are undocumented and do not block a launch.
    busy: bool,
    /// Installed quality tiers (`HD`, `SD`, `UHD`).
    bundles: Vec<String>,
}

fn read_record(dir: &Path) -> Record {
    let Some(json) = read_json(&dir.join("launcherDownloadConfig.json")) else { return Record::default() };
    let app_id = match json.get("appId") {
        Some(Value::String(s)) => Some(s.trim().to_string()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    let state = json.get("state").and_then(Value::as_str).unwrap_or_default().trim().to_ascii_lowercase();
    let bundles = json.get("bundles").and_then(Value::as_object).map(|b| b.keys().cloned().collect());
    Record { app_id, busy: matches!(state.as_str(), "moving" | "repairing"), bundles: bundles.unwrap_or_default() }
}

/// The `-krqlv` value: the one installed tier, else `hd` when installed (the
/// default ok-ww also uses), lowercase as the official launcher passes it.
fn quality_tier(dir: &Path, bundles: &[String]) -> String {
    let mut tiers: Vec<String> = bundles
        .iter()
        .map(|b| b.trim().to_ascii_lowercase())
        .filter(|b| !b.is_empty() && b.chars().all(|c| c.is_ascii_alphanumeric()))
        .collect();
    if tiers.is_empty() {
        let content = dir.join(r"Client\Content");
        tiers = ["hd", "sd", "uhd"]
            .into_iter()
            .filter(|t| content.join(t.to_ascii_uppercase()).is_dir())
            .map(str::to_string)
            .collect();
    }
    match tiers.as_slice() {
        [only] => only.clone(),
        _ if tiers.is_empty() || tiers.iter().any(|t| t == "hd") => "hd".to_string(),
        _ => tiers.into_iter().min().unwrap_or_default(),
    }
}

/// `launcher.exe` in the launcher root that holds a game folder.
fn launcher_for(game_dir: &Path) -> Option<PathBuf> {
    game_dir.parent().map(|root| root.join("launcher.exe")).filter(|p| p.is_file())
}

/// The registered uninstaller, only when it belongs to this game's launcher.
fn uninstall_spec(cmd: &str, game_dir: &Path) -> Option<LaunchSpec> {
    let whole = PathBuf::from(cmd.trim().trim_matches('"'));
    let (program, args) = if whole.is_file() {
        (whole, Vec::new())
    } else {
        let mut parts = split_command_line(cmd);
        if parts.is_empty() {
            return None;
        }
        let program = PathBuf::from(parts.remove(0));
        (program, parts)
    };
    let is_uninst = program.file_name().is_some_and(|n| n.eq_ignore_ascii_case("uninst.exe"));
    let owner = program.parent().map(dir_key);
    let ours = [Some(game_dir), game_dir.parent()].into_iter().flatten().any(|d| owner == Some(dir_key(d)));
    (is_uninst && ours && program.is_file()).then(|| LaunchSpec::exec(program, args))
}

/// `%AppData%\KRLauncher\*\kr_starter_game.json` (newer China launchers) and
/// `...\*\*\kr_starter_game.json`, newest first. Never recursive: the log
/// folders next to them can be huge.
fn starter_files(data: &Path) -> Vec<PathBuf> {
    const NAME: &str = "kr_starter_game.json";
    let subdirs = |d: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(d)
            .map(|it| it.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
            .unwrap_or_default()
    };
    let mut found = Vec::new();
    for level1 in subdirs(data) {
        found.push(level1.join(NAME));
        found.extend(subdirs(&level1).into_iter().map(|d| d.join(NAME)));
    }
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = found
        .into_iter()
        .filter_map(|f| Some((std::fs::metadata(&f).ok().filter(|m| m.is_file())?.modified().ok()?, f)))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    files.into_iter().map(|(_, f)| f).collect()
}

fn starter_path(file: &Path) -> Option<PathBuf> {
    read_json(file)?.get("path").and_then(Value::as_str).and_then(path_value)
}

/// The edition named by a `C<appId>` channel folder.
fn channel_hint(file: &Path) -> Option<Variant> {
    let channel = file.parent()?.file_name()?.to_str()?;
    Variant::from_app_id(channel.strip_prefix('C').or_else(|| channel.strip_prefix('c'))?)
}

/// Parse a small JSON file, tolerating the UTF-8 BOM .NET tools often write.
fn read_json(file: &Path) -> Option<Value> {
    let bytes = std::fs::read(file).ok()?;
    serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).ok()
}

/// An absolute folder from a recorded value that may instead name an exe in
/// it (`"C:\Wuthering Waves\launcher.exe",0`, `C:\WW\uninst.exe /S`).
fn path_value(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    let text = match raw.strip_prefix('"') {
        // A quoted path ends at its closing quote; arguments or an icon index may follow.
        Some(rest) => rest.split('"').next().unwrap_or_default(),
        None => unquoted_path(raw),
    };
    let text = if cfg!(windows) { text.trim().replace('/', r"\") } else { text.trim().to_string() };
    let is_exe = text.len() > 4 && text.get(text.len() - 4..).is_some_and(|e| e.eq_ignore_ascii_case(".exe"));
    let path = if is_exe {
        Path::new(&text).parent()?.to_path_buf()
    } else {
        let trimmed = text.trim_end_matches(['\\', '/']);
        // Keep the separator of a drive root ("D:\"); "D:" is not absolute.
        PathBuf::from(if trimmed.ends_with(':') { text.get(..trimmed.len() + 1).unwrap_or(trimmed) } else { trimmed })
    };
    path.is_absolute().then_some(path)
}

/// The path part of an unquoted value: cut after an exe only when an icon
/// index (`,0`) or switches (` /S`) follow, so folder names that merely contain
/// ".exe" stay whole.
fn unquoted_path(raw: &str) -> &str {
    // ASCII lowercasing keeps byte offsets, so the indices are valid in `raw`.
    let lower = raw.to_ascii_lowercase();
    let cut = lower.match_indices(".exe").map(|(i, _)| i + 4).find(|&end| {
        let rest = &raw[end..];
        let icon = rest
            .strip_prefix(',')
            .map(|n| n.trim().trim_start_matches('-'))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let switches = rest.starts_with(char::is_whitespace) && rest.trim_start().starts_with(['/', '-']);
        icon || switches
    });
    cut.map_or(raw, |end| &raw[..end])
}

/// Steam and Epic copies also carry the launcher's files; their own
/// connectors launch and track them.
fn store_managed(dir: &Path) -> bool {
    dir.components().any(|c| {
        let name = c.as_os_str();
        name.eq_ignore_ascii_case("steamapps") || name.eq_ignore_ascii_case("WutheringWavesj3oFh")
    })
}

/// Comparable form of a path (case-insensitive on Windows).
fn dir_key(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase()
}

#[cfg(windows)]
fn default_sources() -> Sources {
    let env_dir = |var: &str| std::env::var_os(var).map(PathBuf::from);
    Sources {
        entries: registry_entries(),
        launcher_data: env_dir("APPDATA").map(|a| a.join("KRLauncher")).filter(|d| d.is_dir()),
        default_roots: env_dir("ProgramFiles")
            .map(|pf| vec![pf.join("Wuthering Waves"), pf.join("Punishing Gray Raven")])
            .unwrap_or_default(),
    }
}

#[cfg(not(windows))]
fn default_sources() -> Sources {
    Sources::default()
}

/// `KRInstall *` entries from every installed-apps view (the installer is
/// 32-bit, so `WOW6432Node` is the usual one).
#[cfg(windows)]
fn registry_entries() -> Vec<KrEntry> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const ROOTS: [(winreg::HKEY, &str); 3] = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ];
    const PATH_VALUES: [&str; 4] = ["InstallPath", "InstallLocation", "LauncherPath", "DisplayIcon"];
    let mut out = Vec::new();
    for (hive, path) in ROOTS {
        let Ok(root) = RegKey::predef(hive).open_subkey(path) else { continue };
        for name in root.enum_keys().flatten() {
            if !name.get(..10).is_some_and(|p| p.eq_ignore_ascii_case("KRInstall ")) {
                continue;
            }
            let Ok(key) = root.open_subkey(&name) else { continue };
            let text = |v: &str| key.get_value::<String, _>(v).ok().filter(|s| !s.trim().is_empty());
            out.push(KrEntry {
                paths: PATH_VALUES.into_iter().filter_map(text).collect(),
                uninstall_string: text("UninstallString"),
                key: name,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("ugl-kuro-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&root).ok();
            std::fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn file(&self, rel: &str, contents: &[u8]) -> PathBuf {
            let path = self.root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, contents).unwrap();
            path
        }

        /// A launcher root with `launcher.exe`, `uninst.exe` and a game folder; returns the root.
        fn install(&self, rel: &str, game: Game) -> PathBuf {
            self.file(&format!(r"{rel}\launcher.exe"), b"");
            self.file(&format!(r"{rel}\uninst.exe"), b"");
            self.file(&format!(r"{rel}\{}\{}", game.folder(), game.exe()), b"");
            self.root.join(rel)
        }

        fn config(&self, game_dir: &Path, json: &str) {
            std::fs::write(game_dir.join("launcherDownloadConfig.json"), json).unwrap();
        }

        fn entry(&self, key: &str, root: &Path) -> KrEntry {
            KrEntry {
                key: key.into(),
                paths: vec![root.to_string_lossy().into(), format!("{}\\launcher.exe", root.display())],
                uninstall_string: Some(format!("\"{}\\uninst.exe\"", root.display())),
            }
        }

        fn discover(&self, entries: Vec<KrEntry>) -> Discovery {
            self.connector(entries).discover_installed().unwrap()
        }

        fn connector(&self, entries: Vec<KrEntry>) -> KuroConnector {
            KuroConnector {
                sources: Some(Sources {
                    entries,
                    launcher_data: Some(self.root.join("KRLauncher")),
                    default_roots: Vec::new(),
                }),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.root).ok();
        }
    }

    fn ids(d: &Discovery) -> Vec<(&str, Option<&str>)> {
        d.games.iter().map(|g| (g.platform_game_id.as_str(), g.subtitle.as_deref())).collect()
    }

    #[test]
    fn detects_global_install_from_registry() {
        let fx = Fixture::new("global");
        let root = fx.install("Wuthering Waves", Game::WutheringWaves);
        let game_dir = root.join("Wuthering Waves Game");
        fx.config(
            &game_dir,
            r#"{"version":"3.8.0","state":"","appId":"50004","bundles":{"HD":{"version":"3.8.0","state":"","resourcePacks":["common","hd"]}}}"#,
        );
        let connector = fx.connector(vec![fx.entry("KRInstall Wuthering Waves Overseas", &root)]);
        let found = connector.discover_installed().unwrap();
        assert!(found.client_found);
        assert_eq!(ids(&found), [("wuwa_global", None)]);
        let g = &found.games[0];
        assert_eq!(g.title, "Wuthering Waves");
        assert_eq!(g.install_dir.as_deref(), Some(game_dir.as_path()));
        assert_eq!(
            g.launch,
            LaunchSpec::Exec {
                program: game_dir.join("Wuthering Waves.exe"),
                args: vec!["-krqlv=hd".into()],
                cwd: Some(game_dir.clone()),
            }
        );
        assert_eq!(g.uninstall, Some(LaunchSpec::exec(root.join("uninst.exe"), Vec::<String>::new())));
        assert_eq!(g.process.names, ["Client-Win64-Shipping.exe", "Wuthering Waves.exe"]);
        assert_eq!(g.process.exes[1], game_dir.join(WUWA_CLIENT_REL));
        assert_eq!(g.art.cover[0], ArtRef::SteamStore { appid: 3513350 });
        assert_eq!(connector.client_app(), Some(ClientApp::Exe(root.join("launcher.exe"))));
        assert!(connector.watch_dirs().iter().any(|w| w.dir == game_dir));
    }

    #[test]
    fn china_key_and_installed_tier_without_a_record() {
        let fx = Fixture::new("cn");
        let root = fx.install("鸣潮", Game::WutheringWaves);
        let game_dir = root.join("Wuthering Waves Game");
        std::fs::create_dir_all(game_dir.join(r"Client\Content\SD")).unwrap();
        let found = fx.discover(vec![fx.entry("KRInstall Wuthering Waves", &root)]);
        assert_eq!(ids(&found), [("wuwa_cn", Some("China"))]);
        let LaunchSpec::Exec { args, .. } = &found.games[0].launch else { panic!() };
        assert_eq!(args, &["-krqlv=sd"]);
    }

    #[test]
    fn google_key_and_pgr_global() {
        let fx = Fixture::new("google-pgr");
        let wuwa = fx.install("WW Google", Game::WutheringWaves);
        fx.config(&wuwa.join("Wuthering Waves Game"), r#"{"appId":"50004"}"#);
        let pgr = fx.install("Punishing Gray Raven", Game::PunishingGrayRaven);
        // PGR's key is only confirmed to carry the uninstaller, whose folder is the launcher root.
        let pgr_entry = KrEntry {
            key: "KRInstall PGR Overseas".into(),
            paths: Vec::new(),
            uninstall_string: Some(format!("\"{}\\uninst.exe\"", pgr.display())),
        };
        let found = fx.discover(vec![fx.entry("KRInstall Wuthering Waves Overseas Google", &wuwa), pgr_entry]);
        assert_eq!(ids(&found), [("pgr_global", None), ("wuwa_google", Some("Google"))]);
        let pgr_game = &found.games[0];
        assert_eq!(pgr_game.title, "Punishing: Gray Raven");
        let pgr_dir = pgr.join("Punishing Gray Raven Game");
        assert_eq!(
            pgr_game.launch,
            LaunchSpec::Exec { program: pgr_dir.join("PGR.exe"), args: Vec::new(), cwd: Some(pgr_dir) }
        );
        assert_eq!(pgr_game.process.names, ["PGR.exe"]);
        assert!(pgr_game.uninstall.is_some());
        assert!(pgr_game.art.cover.is_empty());
    }

    #[test]
    fn starter_files_at_both_depths_and_recorded_app_id_wins() {
        let fx = Fixture::new("starter");
        let bili = fx.install(r"Games\WW", Game::WutheringWaves).join("Wuthering Waves Game");
        fx.config(&bili, r#"{"appId":"10004","bundles":{"HD":{},"UHD":{}}}"#);
        // Newer China launchers keep the channel folder directly under KRLauncher.
        let path = serde_json::json!({ "path": bili.to_string_lossy().replace('\\', "/") }).to_string();
        fx.file(r"KRLauncher\C10003\kr_starter_game.json", path.as_bytes());
        // A global launcher root (not the game folder) is normalized to its game folder.
        let global = fx.install(r"Games\Wuthering Waves", Game::WutheringWaves);
        let path = serde_json::json!({ "path": global }).to_string();
        fx.file(r"KRLauncher\G153\C50004\kr_starter_game.json", path.as_bytes());

        let found = fx.discover(Vec::new());
        assert!(found.client_found);
        assert_eq!(ids(&found), [("wuwa_bilibili", Some("China · bilibili")), ("wuwa_global", None)]);
        let LaunchSpec::Exec { args, .. } = &found.games[0].launch else { panic!() };
        assert_eq!(args, &["-krqlv=hd"]);
        assert_eq!(found.games[0].uninstall, None);
        assert_eq!(found.games[1].install_dir.as_deref(), Some(global.join("Wuthering Waves Game").as_path()));
    }

    #[test]
    fn shared_folder_is_reported_once_with_its_uninstaller() {
        let fx = Fixture::new("shared");
        let root = fx.install("WW", Game::WutheringWaves);
        let path = serde_json::json!({ "path": root.join("Wuthering Waves Game") }).to_string();
        fx.file(r"KRLauncher\G152\C10003\kr_starter_game.json", path.as_bytes());
        let found = fx.discover(vec![fx.entry("KRInstall Wuthering Waves", &root)]);
        assert_eq!(ids(&found), [("wuwa_cn", Some("China"))]);
        assert!(found.games[0].uninstall.is_some());
    }

    #[test]
    fn stale_records_and_missing_exes_are_skipped() {
        let fx = Fixture::new("stale");
        // Moved install: the registry still points at the old folder.
        let moved = fx.root.join("Old Wuthering Waves");
        // Launcher left behind but the game folder has no exe.
        let empty = fx.root.join("Empty");
        fx.file(r"Empty\Wuthering Waves Game\launcherDownloadConfig.json", br#"{"appId":"50004"}"#);
        let path = serde_json::json!({ "path": fx.root.join("Gone") }).to_string();
        fx.file(r"KRLauncher\G153\C50004\kr_starter_game.json", path.as_bytes());
        let found = fx.discover(vec![
            fx.entry("KRInstall Wuthering Waves Overseas", &moved),
            fx.entry("KRInstall Wuthering Waves", &empty),
        ]);
        assert!(!found.client_found);
        assert!(found.games.is_empty());

        // A launcher alone means the client is installed, with no games yet.
        fx.file(r"Empty\launcher.exe", b"");
        let found = fx.discover(vec![fx.entry("KRInstall Wuthering Waves", &empty)]);
        assert!(found.client_found);
        assert!(found.games.is_empty());
    }

    #[test]
    fn launcher_opens_only_while_it_moves_or_repairs_the_game() {
        let fx = Fixture::new("repair");
        let root = fx.install("WW", Game::WutheringWaves);
        let game_dir = root.join("Wuthering Waves Game");
        let entries = || vec![fx.entry("KRInstall Wuthering Waves Overseas", &root)];
        fx.config(&game_dir, r#"{"appId":"50004","state":"Repairing"}"#);
        assert_eq!(
            fx.discover(entries()).games[0].launch,
            LaunchSpec::exec(root.join("launcher.exe"), Vec::<String>::new())
        );
        // Undocumented states (e.g. a pre-download) keep the direct launch.
        fx.config(&game_dir, r#"{"appId":"50004","state":"predownloading"}"#);
        let LaunchSpec::Exec { program, .. } = &fx.discover(entries()).games[0].launch else { panic!() };
        assert_eq!(program, &game_dir.join("Wuthering Waves.exe"));
    }

    #[test]
    fn store_copies_are_left_to_their_connectors() {
        let fx = Fixture::new("store");
        let steam = fx.install(r"SteamLibrary\steamapps\common\Wuthering Waves", Game::WutheringWaves);
        let path = serde_json::json!({ "path": steam }).to_string();
        fx.file(r"KRLauncher\G153\C50004\kr_starter_game.json", path.as_bytes());
        let connector = fx.connector(Vec::new());
        let found = connector.discover_installed().unwrap();
        assert!(found.games.is_empty());
        assert!(!found.client_found);
        assert_eq!(connector.client_app(), None);
    }

    #[test]
    fn malformed_input_does_not_panic() {
        let fx = Fixture::new("malformed");
        let root = fx.install("WW", Game::WutheringWaves);
        let game_dir = root.join("Wuthering Waves Game");
        fx.file(
            r"WW\Wuthering Waves Game\launcherDownloadConfig.json",
            b"\xEF\xBB\xBF{\"appId\": [1,2], \"bundles\": {\"../x\": 1}, \"state\": 5",
        );
        fx.file(r"KRLauncher\G153\C50004\kr_starter_game.json", b"\xff\xfe not json");
        fx.file(r"KRLauncher\C10003\kr_starter_game.json", br#"{"path": 42}"#);
        fx.file(r"KRLauncher\X\kr_starter_game.json", br#"{"path": "relative\\dir"}"#);
        let junk = KrEntry {
            key: "KRInstall ".into(),
            paths: vec![String::new(), "\"".into(), ".exe".into(), "relative".into(), "C:".into()],
            uninstall_string: Some("\"\"".into()),
        };
        let found = fx.discover(vec![junk, fx.entry("KRInstall Something New", &root)]);
        assert_eq!(found.warnings.len(), 3, "{:?}", found.warnings);
        // An unknown key still finds the game; with no region clue it counts as global.
        assert_eq!(ids(&found), [("wuwa_global", None)]);
        let LaunchSpec::Exec { args, .. } = &found.games[0].launch else { panic!() };
        assert_eq!(args, &["-krqlv=hd"]);
        assert_eq!(found.games[0].install_dir.as_deref(), Some(game_dir.as_path()));
    }

    #[test]
    fn clues_naming_the_other_game_do_not_hide_an_install() {
        let fx = Fixture::new("mismatch");
        let wuwa = fx.install("WW", Game::WutheringWaves);
        fx.config(&wuwa.join("Wuthering Waves Game"), r#"{"appId":"50015"}"#);
        // PGR's global launcher uses appId 50004, which is also WuWa's resource id.
        let pgr = fx.install("PGR", Game::PunishingGrayRaven);
        fx.config(&pgr.join("Punishing Gray Raven Game"), r#"{"appId":"50004"}"#);
        let found = fx.discover(vec![fx.entry("KRInstall Odd", &wuwa), fx.entry("KRInstall PGR Overseas", &pgr)]);
        assert_eq!(ids(&found), [("pgr_global", None), ("wuwa_global", None)]);

        // A channel folder named after WuWa's id still finds a PGR install.
        let fx = Fixture::new("mismatch-channel");
        let pgr = fx.install("PGR", Game::PunishingGrayRaven);
        let path = serde_json::json!({ "path": pgr }).to_string();
        fx.file(r"KRLauncher\G143\C50004\kr_starter_game.json", path.as_bytes());
        assert_eq!(ids(&fx.discover(Vec::new())), [("pgr_global", None)]);
    }

    #[test]
    fn mainland_sdk_marks_an_unrecorded_install_as_china() {
        let fx = Fixture::new("sdk");
        let root = fx.install("WW", Game::WutheringWaves);
        std::fs::create_dir_all(root.join(r"Wuthering Waves Game\Client\Binaries\Win64\ThirdParty\KrPcSdk_Mainland"))
            .unwrap();
        let found = fx.discover(vec![fx.entry("KRInstall Unknown", &root)]);
        assert_eq!(ids(&found), [("wuwa_cn", Some("China"))]);
    }

    #[test]
    fn path_values() {
        assert_eq!(path_value(r#""C:\Wuthering Waves\launcher.exe",0"#), Some(PathBuf::from(r"C:\Wuthering Waves")));
        assert_eq!(path_value(r#""D:\WW\uninst.exe" /S"#), Some(PathBuf::from(r"D:\WW")));
        assert_eq!(path_value(r"E:/Wuthering Waves/"), Some(PathBuf::from(r"E:\Wuthering Waves")));
        assert_eq!(path_value(r"C:\WW\launcher.exe,0"), Some(PathBuf::from(r"C:\WW")));
        assert_eq!(path_value(r"C:\WW\launcher.exe,-101"), Some(PathBuf::from(r"C:\WW")));
        assert_eq!(path_value(r"D:\WW\uninst.exe /S"), Some(PathBuf::from(r"D:\WW")));
        assert_eq!(path_value(r"D:\Games.exe backup\WW"), Some(PathBuf::from(r"D:\Games.exe backup\WW")));
        assert_eq!(path_value(r"D:\my.executables\WW\"), Some(PathBuf::from(r"D:\my.executables\WW")));
        assert_eq!(path_value(r"D:\"), Some(PathBuf::from(r"D:\")));
        assert_eq!(path_value("D:"), None);
        assert_eq!(path_value("relative"), None);
        assert_eq!(path_value("  "), None);
    }

    #[test]
    fn tiers() {
        let dir = std::env::temp_dir().join("ugl-kuro-no-such-dir");
        assert_eq!(quality_tier(&dir, &["UHD".into()]), "uhd");
        assert_eq!(quality_tier(&dir, &["SD".into(), "UHD".into()]), "sd");
        assert_eq!(quality_tier(&dir, &[]), "hd");
    }
}
