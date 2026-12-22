//! Folders kept in sync by a cloud provider's own desktop client. Backing up
//! into one of these is the simplest "cloud" backend: no credentials in this
//! app at all, and the provider's client handles upload, retries and quota.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct SyncFolder {
    pub provider: &'static str,
    pub path: PathBuf,
}

/// Detected sync folders on this PC (existing directories only).
pub fn detect() -> Vec<SyncFolder> {
    let mut out: Vec<SyncFolder> = Vec::new();
    let mut push = |provider: &'static str, path: PathBuf| {
        if path.is_dir() && !out.iter().any(|f| f.path == path) {
            out.push(SyncFolder { provider, path });
        }
    };
    let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());

    // OneDrive sets these for the personal and work/school accounts.
    for (var, label) in [
        ("OneDriveConsumer", "OneDrive"),
        ("OneDriveCommercial", "OneDrive (work or school)"),
        ("OneDrive", "OneDrive"),
    ] {
        if let Some(p) = std::env::var_os(var) {
            push(label, PathBuf::from(p));
        }
    }

    // Dropbox records its folder in info.json.
    let dropbox_info = [
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Dropbox").join("info.json")),
        std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("Dropbox").join("info.json")),
        home.as_ref().map(|h| h.join(".dropbox").join("info.json")),
    ];
    for info in dropbox_info.into_iter().flatten() {
        for path in dropbox_paths(&info) {
            push("Dropbox", path);
        }
    }

    // Google Drive for desktop: a virtual drive with "My Drive" (streaming),
    // or a mirrored "My Drive" folder in the profile.
    // Only probe drive letters when Drive for desktop is installed (probing a
    // disconnected network drive can stall).
    let drivefs =
        std::env::var_os("LOCALAPPDATA").is_some_and(|a| PathBuf::from(a).join("Google").join("DriveFS").is_dir());
    if cfg!(windows) && drivefs {
        for letter in b'D'..=b'Z' {
            push("Google Drive", PathBuf::from(format!("{}:\\My Drive", letter as char)));
        }
    }
    if let Some(h) = &home {
        push("Google Drive", h.join("My Drive"));
        push("Google Drive", h.join("Google Drive"));
        push("Dropbox", h.join("Dropbox"));
        push("iCloud Drive", h.join("iCloudDrive"));
        push("iCloud Drive", h.join("Library").join("Mobile Documents").join("com~apple~CloudDocs"));
    }
    out
}

fn dropbox_paths(info: &Path) -> Vec<PathBuf> {
    let Ok(raw) = std::fs::read_to_string(info) else { return Vec::new() };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else { return Vec::new() };
    ["personal", "business"].iter().filter_map(|k| json.get(k)?.get("path")?.as_str().map(PathBuf::from)).collect()
}
