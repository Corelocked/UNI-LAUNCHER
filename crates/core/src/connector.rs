use crate::{DiscoveredGame, PlatformId, Result, UpdateState};
use serde::Serialize;

/// How a platform supports a given feature. Shown in the UI so users know
/// exactly what kind of integration they are relying on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    /// Documented, sanctioned API or protocol.
    Official,
    /// Read from local files or the registry; no account needed.
    Local,
    /// Undocumented but widely used; opt-in only.
    Unofficial,
    /// We can only open the native client at the right place.
    DeepLink,
    None,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Capabilities {
    pub installed_detection: Support,
    pub launch: Support,
    /// Can a *specific* item (profile, instance) be launched, or only the client?
    pub launch_granularity: LaunchGranularity,
    pub uninstall: Support,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchGranularity {
    Game,
    /// Launching opens the native client; the user picks the instance there.
    ClientOnly,
}

/// Result of a local scan. `client_found == false` means the platform is not
/// installed, which is distinct from "installed with zero games".
#[derive(Debug, Default)]
pub struct Discovery {
    pub client_found: bool,
    pub games: Vec<DiscoveredGame>,
    /// Owned games the store's own client lists locally, installed or not.
    /// `None` = unknown (no such list, or unreadable): ownership recorded
    /// earlier is then left alone.
    pub owned: Option<Vec<DiscoveredGame>>,
    /// Non-fatal problems worth surfacing (unreadable manifest, unsupported format...).
    pub warnings: Vec<String>,
}

/// A store or launcher integration. M1 covers local discovery only; account
/// linking, owned-library sync and playtime import arrive in later milestones.
///
/// `discover_installed` does blocking filesystem/registry work and is always
/// called from a blocking thread pool, never from the async runtime directly.
pub trait PlatformConnector: Send + Sync + 'static {
    fn id(&self) -> PlatformId;
    fn capabilities(&self) -> Capabilities;
    fn discover_installed(&self) -> Result<Discovery>;

    /// The platform's own launcher app on this PC, used to show its real icon.
    /// Blocking (filesystem/registry); `None` when it is not installed.
    fn client_app(&self) -> Option<ClientApp> {
        None
    }

    /// Folders whose changes mean installed games changed (a manifest was
    /// added, updated or removed), so the library can rescan without polling.
    /// Blocking; called once at startup and after each scan.
    fn watch_dirs(&self) -> Vec<WatchDir> {
        Vec::new()
    }

    /// The current update state of one installed game, read cheaply enough to
    /// poll every few seconds while it downloads. `Err` = can't tell right now
    /// (or unsupported), `Ok(None)` = no update pending. Blocking.
    fn update_progress(&self, _platform_game_id: &str, _install_dir: &std::path::Path) -> Result<Option<UpdateState>> {
        Err(crate::Error::Unsupported("live update progress".into()))
    }
}

/// A folder to watch for install changes (not recursive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchDir {
    pub dir: std::path::PathBuf,
    /// File extensions that matter (lowercase, no dot); empty = any entry,
    /// e.g. a per-game folder being created or deleted.
    pub extensions: Vec<&'static str>,
}

impl WatchDir {
    pub fn new(dir: impl Into<std::path::PathBuf>, extensions: &[&'static str]) -> Self {
        Self { dir: dir.into(), extensions: extensions.to_vec() }
    }

    /// Whether a change to `path` is relevant.
    pub fn matches(&self, path: &std::path::Path) -> bool {
        if path.parent() != Some(self.dir.as_path()) {
            return false;
        }
        self.extensions.is_empty()
            || path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| self.extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
    }
}

/// An installed launcher application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientApp {
    Exe(std::path::PathBuf),
    /// An `.ico`/`.png` the launcher ships for itself (when its exe is a
    /// generic host, e.g. CurseForge running inside Overwolf).
    IconFile(std::path::PathBuf),
    /// A Microsoft Store (MSIX) app, by AppUserModelID.
    Packaged {
        aumid: String,
    },
}
