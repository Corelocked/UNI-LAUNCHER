//! Installs game updates without the game's own launcher, for games published
//! as HoYoPlay "chunked builds" (Honkai: Star Rail, Genshin Impact).
//!
//! HoYoPlay's public, sign-in free API lists, per game version, every file
//! with its checksum and the compressed chunks it is made of. An update is:
//!
//! 1. **Plan** ([`plan`]): compare the installed version's manifest with the
//!    new one and with the files on disk.
//! 2. **Download** ([`download`]): build each new or changed file in a staging
//!    folder inside the game folder, reusing chunks the installed files already
//!    contain. Every chunk and every finished file is checked. The installed
//!    game isn't touched, so this can be stopped and resumed at any time.
//! 3. **Install** ([`install`]): once *everything* is staged, move the files
//!    into place, delete the ones the new version dropped, and record the new
//!    version in `config.ini`. A journal makes an interrupted install
//!    resumable.
//!
//! Only files HoYoPlay itself lists are written or deleted; they end up byte
//! for byte what HoYoPlay would install.

mod api;
mod engine;
mod manifest;

pub use api::{Source, plan};
pub use engine::{check_ready, discard, download, install, pending_install};
pub use manifest::{Chunk, File};

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Inside the game folder (same drive, so installing is just renames).
pub(crate) const STAGING_DIR: &str = ".unilauncher-update";

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The user paused it.
    Stopped,
    /// The game is running, so its files can't be replaced.
    GameRunning,
    /// This Windows user may not write to the game folder.
    NotWritable(PathBuf),
    /// Needs HoYoPlay, with the reason.
    Unsupported(String),
    Network(String),
    /// The server answered with something unexpected.
    Server(String),
    Io(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stopped => write!(f, "the update was paused"),
            Self::GameRunning => write!(f, "the game is running; close it and resume the update"),
            Self::NotWritable(dir) => {
                write!(f, "no permission to change {}; update this game in HoYoPlay instead", dir.display())
            }
            Self::Unsupported(why) => write!(f, "{why}; update this game in HoYoPlay instead"),
            Self::Network(e) => write!(f, "download failed: {e}"),
            Self::Server(e) => write!(f, "{e}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    pub(crate) fn io(path: &std::path::Path, e: std::io::Error) -> Self {
        Self::Io(format!("{}: {e}", path.display()))
    }
}

/// What an update will do.
#[derive(Debug, Clone)]
pub struct Plan {
    pub from: String,
    pub to: String,
    /// New and changed files.
    pub(crate) files: Vec<Job>,
    /// Files of the old version the new one no longer has.
    pub(crate) delete: Vec<String>,
    /// Compressed bytes to download.
    pub download_bytes: u64,
    /// Space the staged files need until they are installed.
    pub disk_bytes: u64,
}

impl Plan {
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    pub fn delete_count(&self) -> usize {
        self.delete.len()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub file: File,
    /// One per chunk.
    pub origins: Vec<Origin>,
    /// `<prefix>/<chunk id><suffix>` is a chunk's URL.
    pub url: std::sync::Arc<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    Download,
    /// The same bytes are in an installed file.
    Installed {
        name: String,
        offset: u64,
    },
}

/// Shared with the UI while [`download`] runs.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    stop: AtomicBool,
}

impl Progress {
    /// Downloaded and total compressed bytes.
    pub fn bytes(&self) -> (u64, u64) {
        let total = self.total.load(Ordering::Relaxed);
        (self.done.load(Ordering::Relaxed).min(total), total)
    }

    /// Stop downloading soon; what is staged stays for a later resume.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.stopped() { Err(Error::Stopped) } else { Ok(()) }
    }

    pub(crate) fn add_done(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }

    pub(crate) fn add_total(&self, n: u64) {
        self.total.fetch_add(n, Ordering::Relaxed);
    }
}
