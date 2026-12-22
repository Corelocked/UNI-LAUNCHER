//! Save-game backup and sync.
//!
//! * `manifest` – downloads and indexes the Ludusavi manifest (save locations
//!   crowd-sourced from PCGamingWiki) into a local SQLite file.
//! * `resolve`  – turns manifest path templates into concrete files on this PC,
//!   and maps them to portable paths (`winAppData/Game/save.dat`) so a backup
//!   taken on one machine restores on another.
//! * `snapshot` – content-hashed, zstd-compressed tar snapshots and restore.
//! * `crypto`   – optional end-to-end encryption (Argon2id + XChaCha20-Poly1305).
//! * `repo`     – the snapshot repository layout on any storage backend.
//! * `backend`  – storage backends: local/synced folder, WebDAV, S3.
//!
//! Only files are covered. Registry-based saves (a minority of Windows games)
//! are not backed up yet.

pub mod backend;
pub mod crypto;
pub mod manifest;
pub mod repo;
pub mod resolve;
pub mod snapshot;
pub mod sync_folders;

pub use backend::{BackendConfig, CloudStorageProvider, ObjectMeta};
pub use manifest::{ManifestGame, ManifestIndex, ManifestStatus};
pub use repo::{Repo, RepoInfo};
pub use resolve::{Roots, SaveFile, SaveSet, Store};
pub use snapshot::{FileEntry, Reason, SnapshotMeta};

use ugl_core::Error;

pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("OS random number generator unavailable");
    buf
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub(crate) fn task_err(e: tokio::task::JoinError) -> Error {
    Error::Task(e.to_string())
}

/// This machine's name, recorded in snapshots so the UI can say where a save came from.
pub fn machine_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .unwrap_or_else(|| "Unknown PC".into())
}

/// A stable, filesystem- and URL-safe folder name for a game.
pub fn slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut dash = false;
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
        if out.len() >= 60 {
            break;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() { "game".into() } else { trimmed.to_string() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn slugs_are_safe() {
        assert_eq!(super::slug("Celeste"), "celeste");
        assert_eq!(super::slug("Baldur's Gate 3™"), "baldur-s-gate-3");
        assert_eq!(super::slug("  ---  "), "game");
        assert_eq!(super::slug("ÉLITE: Dangerous"), "lite-dangerous");
    }
}
