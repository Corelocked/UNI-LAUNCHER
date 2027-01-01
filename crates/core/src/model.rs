use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How to start (or uninstall) a game. Connectors produce these at scan time
/// and they are persisted as JSON, so launching never has to re-scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LaunchSpec {
    /// Hand a URI to the OS protocol handler (`steam://`, `com.epicgames.launcher://`, ...).
    Uri { uri: String },
    /// Run an executable directly.
    Exec {
        program: PathBuf,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<PathBuf>,
    },
    /// Activate a packaged (MSIX/UWP/GDK) app by its Application User Model ID.
    PackagedApp { aumid: String },
}

impl LaunchSpec {
    pub fn exec(program: impl Into<PathBuf>, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::Exec { program: program.into(), args: args.into_iter().map(Into::into).collect(), cwd: None }
    }

    /// Only direct executables can receive user-supplied extra arguments.
    pub fn accepts_extra_args(&self) -> bool {
        matches!(self, Self::Exec { .. })
    }

    pub fn with_extra_args(self, extra: &[String]) -> Self {
        match self {
            Self::Exec { program, mut args, cwd } => {
                args.extend(extra.iter().cloned());
                Self::Exec { program, args, cwd }
            }
            other => other,
        }
    }
}

/// Which artwork slot an image fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtKind {
    /// Portrait box art (2:3), used by grid cards.
    Cover,
    /// Wide banner, used by the detail panel and hero layout.
    Hero,
    /// Transparent title logo drawn over the hero.
    Logo,
}

impl ArtKind {
    pub const ALL: [ArtKind; 3] = [Self::Cover, Self::Hero, Self::Logo];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Hero => "hero",
            Self::Logo => "logo",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// Where an image can be obtained, tried in order by the artwork worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArtRef {
    /// A local file (e.g. Steam's own library cache). Free and offline.
    File { path: PathBuf },
    /// A direct image URL (e.g. Epic catalog key images).
    Url { url: String },
    /// Resolve via Steam's public store-browse API (hashed asset paths).
    SteamStore { appid: u32 },
    /// Match a non-Steam game title against Steam's public store search to borrow
    /// official high-res Steam artwork with no API key required.
    SteamTitleSearch { title: String },
    /// Look up by Steam appid or title on SteamGridDB (requires the user's API key).
    SteamGridDb { title: String, steam_appid: Option<u32> },
    /// Mojang's official key art for a Minecraft: Java Edition version
    /// (`None` = the latest release), from the launcher news feed and the
    /// version's minecraft.net article.
    MinecraftVersion { version: Option<String> },
    /// The share image (`og:image`) of a game's official web page. Skipped
    /// when smaller than 800 px wide (some sites only share a logo).
    PageImage { page: String },
}

/// Candidate image sources per slot, best first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtHints {
    pub cover: Vec<ArtRef>,
    pub hero: Vec<ArtRef>,
    pub logo: Vec<ArtRef>,
}

impl ArtHints {
    pub fn get(&self, kind: ArtKind) -> &[ArtRef] {
        match kind {
            ArtKind::Cover => &self.cover,
            ArtKind::Hero => &self.hero,
            ArtKind::Logo => &self.logo,
        }
    }

    pub fn get_mut(&mut self, kind: ArtKind) -> &mut Vec<ArtRef> {
        match kind {
            ArtKind::Cover => &mut self.cover,
            ArtKind::Hero => &mut self.hero,
            ArtKind::Logo => &mut self.logo,
        }
    }
}

/// How the playtime tracker recognizes a running copy of a game. Matching only
/// ever looks at process names, executable paths and (for JVMs) command lines;
/// it never opens game memory.
///
/// When a connector leaves this empty, the library falls back to "any process
/// whose executable lives under the install directory".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessHints {
    /// Any executable under one of these directories (the most specific directory wins).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirs: Vec<PathBuf>,
    /// Exact executable paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exes: Vec<PathBuf>,
    /// Executable file names, used only when the OS hides a process's path
    /// (e.g. games protected by kernel anti-cheat).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// Minecraft-style JVMs whose `--gameDir` is one of these directories.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jvm_game_dirs: Vec<PathBuf>,
    /// Claim Minecraft JVMs that no more specific source matched.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub jvm_fallback: bool,
}

impl ProcessHints {
    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty()
            && self.exes.is_empty()
            && self.names.is_empty()
            && self.jvm_game_dirs.is_empty()
            && !self.jvm_fallback
    }
}

/// One game copy as reported by a connector: from a local scan (installed) or
/// from an account's owned-library sync (possibly not installed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredGame {
    /// Stable ID within the platform (Steam appid, Epic AppName, package family, folder name...).
    pub platform_game_id: String,
    pub title: String,
    /// Secondary line, e.g. "Minecraft 1.21.1 · NeoForge" or "PBE".
    pub subtitle: Option<String>,
    pub install_dir: Option<PathBuf>,
    pub launch: LaunchSpec,
    /// Starts the game itself, without its store's launcher. Only set when the
    /// game is known to work that way (no DRM, sign-in or sandbox skipped).
    #[serde(default)]
    pub direct: Option<LaunchSpec>,
    /// The id this copy had in earlier app versions; its row is renamed so
    /// history and overrides carry over.
    #[serde(default)]
    pub former_id: Option<String>,
    pub uninstall: Option<LaunchSpec>,
    /// Opens the store client's install flow for a not-installed copy.
    pub install: Option<LaunchSpec>,
    /// Unix seconds, when the platform records it locally.
    pub last_played: Option<i64>,
    /// Total seconds, when the platform records it locally.
    pub playtime_secs: Option<i64>,
    /// Whether this copy may be auto-grouped with same-titled games from other
    /// platforms. Off for things like modpack instances whose names collide by accident.
    pub group_by_title: bool,
    #[serde(default)]
    pub art: ArtHints,
    /// How the tracker recognizes this game running. Empty = use `install_dir`.
    #[serde(default)]
    pub process: ProcessHints,
    /// A pending or running game update, when the launcher records it locally.
    #[serde(default)]
    pub update: Option<UpdateState>,
    /// Where to look online for a newer version (launchers that only know
    /// about updates after asking their server).
    #[serde(default)]
    pub update_check: Option<UpdateCheck>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStatus {
    /// An update is waiting (queued or scheduled in the launcher).
    Available,
    Downloading,
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateState {
    pub status: UpdateStatus,
    /// Bytes downloaded so far / to download in total, when known.
    pub downloaded: Option<u64>,
    pub total: Option<u64>,
    /// The version the update brings, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Opens the launcher where the update can be started or watched. `None`
    /// means the platform's default place (Steam's Downloads page).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<LaunchSpec>,
    /// This app can download and install the update itself.
    #[serde(default)]
    pub in_app: bool,
}

impl UpdateState {
    pub fn new(status: UpdateStatus) -> Self {
        Self { status, downloaded: None, total: None, version: None, open: None, in_app: false }
    }
}

/// How to find out online whether a newer version of an installed game is
/// out, for launchers that record nothing locally until they check
/// themselves. Connectors stay offline; the app's update worker resolves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheck {
    /// The version installed now, as the launcher records it.
    pub installed_version: String,
    pub feed: UpdateFeed,
    /// Opens the launcher where the update can be started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<LaunchSpec>,
}

/// A public, sign-in free source of a launcher's current game versions.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UpdateFeed {
    /// HoYoPlay's game-branches API (`getGameBranches`), the same list the
    /// launcher itself checks; `biz` names the game in it.
    Hoyoplay { url: String, biz: String },
}

impl UpdateFeed {
    /// Whether this app can install the update itself. Star Rail and Genshin
    /// publish complete builds for the previous version too, which the updater
    /// needs; the other HoYoPlay games don't, or split them into optional packs.
    pub fn in_app(&self) -> bool {
        let Self::Hoyoplay { biz, .. } = self;
        biz.starts_with("hkrpg_") || biz.starts_with("hk4e_")
    }
}

/// Whether dotted version `latest` is newer than `installed` (`4.8.0` >
/// `4.7.0`). Versions that aren't plain numbers never count as newer: a false
/// "update available" is worse than a missed one.
pub fn is_newer_version(latest: &str, installed: &str) -> bool {
    let parse = |v: &str| v.trim().split('.').map(|p| p.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    let (Some(mut a), Some(mut b)) = (parse(latest), parse(installed)) else { return false };
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

impl DiscoveredGame {
    pub fn new(platform_game_id: impl Into<String>, title: impl Into<String>, launch: LaunchSpec) -> Self {
        Self {
            platform_game_id: platform_game_id.into(),
            title: title.into(),
            subtitle: None,
            install_dir: None,
            launch,
            direct: None,
            former_id: None,
            uninstall: None,
            install: None,
            last_played: None,
            playtime_secs: None,
            group_by_title: true,
            art: ArtHints::default(),
            process: ProcessHints::default(),
            update: None,
            update_check: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_newer_version;

    #[test]
    fn compares_dotted_versions() {
        assert!(is_newer_version("4.8.0", "4.7.0"));
        assert!(is_newer_version("4.10", "4.9.5"));
        assert!(is_newer_version("4.8.0.1", "4.8"));
        assert!(!is_newer_version("4.8", "4.8.0"));
        assert!(!is_newer_version("4.7.0", "4.8.0"));
        assert!(!is_newer_version("4.8.0-beta", "4.7.0"), "unparsable never counts");
        assert!(!is_newer_version("", "4.7.0"));
    }
}
