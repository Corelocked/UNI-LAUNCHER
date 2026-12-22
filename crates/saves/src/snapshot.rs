//! Snapshots: a zstd-compressed tar of the save files (stored under their
//! portable paths) plus a JSON description with a SHA-256 per file.
//!
//! The *tree hash* (a hash over all paths and file hashes) identifies a save
//! state: equal tree hashes mean identical saves, which is how unchanged
//! saves are skipped and how sync conflicts are detected.

use crate::resolve::SaveFile;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};
use ugl_core::{Error, Result};

pub const FORMAT: u32 = 1;
/// Refuse to snapshot more than this (some games keep gigabytes of
/// shader caches or replays next to their saves).
pub const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
const ZSTD_LEVEL: i32 = 9;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    /// Portable path, e.g. `winAppData/Celeste/Saves/0.celeste`.
    pub path: String,
    pub size: u64,
    /// Unix seconds.
    pub modified: i64,
    pub sha256: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// "Back up now" in the UI.
    Manual,
    /// After a play session ended.
    Auto,
    /// Taken right before a restore overwrote the files, so it can be undone.
    PreRestore,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotMeta {
    pub format: u32,
    pub id: String,
    /// Display title of the game.
    pub game: String,
    pub created_at: i64,
    pub machine: String,
    pub reason: Reason,
    pub tree_hash: String,
    pub files: Vec<FileEntry>,
    /// Uncompressed bytes.
    pub size: u64,
    /// Bytes of the stored archive.
    pub archive_size: u64,
}

/// The current state of a game's save files on this PC.
#[derive(Debug, Clone, Serialize)]
pub struct LocalState {
    pub files: Vec<FileEntry>,
    pub tree_hash: String,
    pub size: u64,
    /// Newest modification time among the files (unix seconds).
    pub modified: Option<i64>,
}

impl LocalState {
    fn from_entries(mut files: Vec<FileEntry>) -> Self {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let tree_hash = tree_hash(&files);
        let size = files.iter().map(|f| f.size).sum();
        let modified = files.iter().map(|f| f.modified).max();
        Self { files, tree_hash, size, modified }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

pub fn tree_hash(files: &[FileEntry]) -> String {
    let mut sorted: Vec<&FileEntry> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut h = Sha256::new();
    for f in sorted {
        h.update(f.path.as_bytes());
        h.update([0]);
        h.update(f.sha256.as_bytes());
        h.update(b"\n");
    }
    crate::hex(&h.finalize())
}

/// Sortable, unique snapshot id: `<unix millis>-<random>`.
pub fn new_id(now: time::OffsetDateTime) -> String {
    let ms = now.unix_timestamp_nanos() / 1_000_000;
    format!("{ms:013}-{}", crate::hex(&crate::random_bytes::<3>()))
}

pub fn valid_id(id: &str) -> bool {
    let mut parts = id.splitn(2, '-');
    let ms = parts.next().unwrap_or_default();
    let rand = parts.next().unwrap_or_default();
    ms.len() == 13
        && ms.bytes().all(|b| b.is_ascii_digit())
        && rand.len() == 6
        && rand.bytes().all(|b| b.is_ascii_hexdigit())
}

fn modified_secs(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn check_total(total: u64) -> Result<()> {
    if total > MAX_TOTAL_BYTES {
        return Err(Error::Unsupported(format!(
            "these save files total {} MB, more than the {} MB limit for a backup",
            total / (1024 * 1024),
            MAX_TOTAL_BYTES / (1024 * 1024)
        )));
    }
    Ok(())
}

/// Hash the files without archiving them (cheap enough for a pre-launch check).
pub fn scan(files: &[SaveFile]) -> Result<LocalState> {
    let mut entries = Vec::with_capacity(files.len());
    let mut total = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    for f in files {
        let Ok(mut file) = std::fs::File::open(&f.path) else { continue };
        let meta = file.metadata().map_err(|e| Error::io(&f.path, e))?;
        let mut h = Sha256::new();
        let mut size = 0u64;
        loop {
            let n = file.read(&mut buf).map_err(|e| Error::io(&f.path, e))?;
            if n == 0 {
                break;
            }
            size += n as u64;
            h.update(&buf[..n]);
        }
        total += size;
        check_total(total)?;
        entries.push(FileEntry {
            path: f.portable.clone(),
            size,
            modified: modified_secs(&meta),
            sha256: crate::hex(&h.finalize()),
        });
    }
    Ok(LocalState::from_entries(entries))
}

/// Read, hash and archive the files in one pass.
pub fn build(files: &[SaveFile]) -> Result<(LocalState, Vec<u8>)> {
    let encoder = zstd::stream::write::Encoder::new(Vec::new(), ZSTD_LEVEL).map_err(Error::IoBare)?;
    let mut tar = tar::Builder::new(encoder);
    let mut entries = Vec::with_capacity(files.len());
    let mut total = 0u64;
    let mut sorted: Vec<&SaveFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.portable.cmp(&b.portable));
    for f in sorted {
        // A file can vanish between resolving and reading (game still writing).
        let data = match std::fs::read(&f.path) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(&f.path, e)),
        };
        total += data.len() as u64;
        check_total(total)?;
        let modified = std::fs::metadata(&f.path).map(|m| modified_secs(&m)).unwrap_or(0);
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(modified.max(0) as u64);
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut header, &f.portable, data.as_slice()).map_err(|e| Error::io(&f.path, e))?;
        entries.push(FileEntry {
            path: f.portable.clone(),
            size: data.len() as u64,
            modified,
            sha256: crate::hex(&Sha256::digest(&data)),
        });
    }
    let encoder = tar.into_inner().map_err(Error::IoBare)?;
    let archive = encoder.finish().map_err(Error::IoBare)?;
    Ok((LocalState::from_entries(entries), archive))
}

#[derive(Debug, Clone, Serialize)]
pub struct Restored {
    pub files: usize,
    pub bytes: u64,
    /// Portable paths that have no location on this PC (e.g. the game's install
    /// folder is unknown here).
    pub skipped: Vec<String>,
}

/// Verify every file in the archive against the snapshot description, then
/// write them to the locations `target` maps them to. Nothing is written
/// unless the whole archive verifies. Existing files are overwritten; files
/// that are not in the snapshot are left alone.
pub fn restore(archive: &[u8], meta: &SnapshotMeta, target: impl Fn(&str) -> Option<PathBuf>) -> Result<Restored> {
    let expected: HashMap<&str, &FileEntry> = meta.files.iter().map(|f| (f.path.as_str(), f)).collect();
    // Bound decompression by what the description promises (+ tar overhead),
    // so a corrupted or hostile archive cannot exhaust memory or disk.
    let limit = meta.size + 1024 * (meta.files.len() as u64 + 16) * 2 + 1024 * 1024;
    let decoder = zstd::stream::read::Decoder::new(archive).map_err(Error::IoBare)?;
    let mut tar = tar::Archive::new(decoder.take(limit));
    let mut contents: HashMap<String, Vec<u8>> = HashMap::with_capacity(expected.len());
    let bad = |detail: String| Error::parse("save backup", detail);

    for entry in tar.entries().map_err(Error::IoBare)? {
        let mut entry = entry.map_err(|e| bad(format!("archive is damaged: {e}")))?;
        if entry.header().entry_type() != tar::EntryType::Regular {
            continue;
        }
        let path = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let Some(want) = expected.get(path.as_str()) else {
            return Err(bad(format!("unexpected file {path} in archive")));
        };
        let mut data = Vec::with_capacity(want.size as usize);
        (&mut entry).take(want.size + 1).read_to_end(&mut data).map_err(|e| bad(format!("{path}: {e}")))?;
        if data.len() as u64 != want.size || crate::hex(&Sha256::digest(&data)) != want.sha256 {
            return Err(bad(format!("{path} does not match its checksum")));
        }
        contents.insert(path, data);
    }
    if let Some(missing) = meta.files.iter().find(|f| !contents.contains_key(&f.path)) {
        return Err(bad(format!("archive is missing {}", missing.path)));
    }

    let mut report = Restored { files: 0, bytes: 0, skipped: Vec::new() };
    for f in &meta.files {
        let Some(dest) = target(&f.path) else {
            report.skipped.push(f.path.clone());
            continue;
        };
        let data = &contents[&f.path];
        crate::backend::local_write_atomic(&dest, data)?;
        if f.modified > 0
            && let Ok(file) = std::fs::OpenOptions::new().write(true).open(&dest)
        {
            let _ = file.set_modified(UNIX_EPOCH + Duration::from_secs(f.modified as u64));
        }
        report.files += 1;
        report.bytes += f.size;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ugl-snap-{name}-{}", crate::hex(&crate::random_bytes::<4>())));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn build_restore_roundtrip_and_verification() {
        let src = temp_dir("src");
        std::fs::create_dir_all(src.join("Saves")).unwrap();
        std::fs::write(src.join("Saves/0.sav"), b"slot zero").unwrap();
        std::fs::write(src.join("settings.ini"), vec![7u8; 100_000]).unwrap();
        let files = vec![
            SaveFile { portable: "base/Saves/0.sav".into(), path: src.join("Saves/0.sav") },
            SaveFile { portable: "base/settings.ini".into(), path: src.join("settings.ini") },
        ];
        let scanned = scan(&files).unwrap();
        let (state, archive) = build(&files).unwrap();
        assert_eq!(scanned.tree_hash, state.tree_hash);
        assert_eq!(state.files.len(), 2);
        assert!(archive.len() < 2_000, "compressed {}", archive.len());

        let meta = SnapshotMeta {
            format: FORMAT,
            id: new_id(time::OffsetDateTime::now_utc()),
            game: "Test".into(),
            created_at: 0,
            machine: "pc".into(),
            reason: Reason::Manual,
            tree_hash: state.tree_hash.clone(),
            files: state.files.clone(),
            size: state.size,
            archive_size: archive.len() as u64,
        };
        assert!(valid_id(&meta.id));

        let dst = temp_dir("dst");
        let map = |p: &str| p.strip_prefix("base/").map(|rel| dst.join(rel));
        let r = restore(&archive, &meta, map).unwrap();
        assert_eq!(r.files, 2);
        assert_eq!(std::fs::read(dst.join("Saves/0.sav")).unwrap(), b"slot zero");
        let restored = vec![
            SaveFile { portable: "base/Saves/0.sav".into(), path: dst.join("Saves/0.sav") },
            SaveFile { portable: "base/settings.ini".into(), path: dst.join("settings.ini") },
        ];
        let rescanned = scan(&restored).unwrap();
        assert_eq!(rescanned.tree_hash, state.tree_hash);
        assert_eq!(rescanned.modified, state.modified, "modification times are restored");

        // A tampered description is rejected before anything is written.
        let mut tampered = meta.clone();
        tampered.files[0].sha256 = "00".repeat(32);
        let dst2 = temp_dir("dst2");
        assert!(restore(&archive, &tampered, |p: &str| p.strip_prefix("base/").map(|r| dst2.join(r))).is_err());
        assert!(std::fs::read_dir(&dst2).unwrap().next().is_none());

        for d in [src, dst, dst2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn tree_hash_is_order_independent() {
        let a = FileEntry { path: "a".into(), size: 1, modified: 0, sha256: "1".into() };
        let b = FileEntry { path: "b".into(), size: 1, modified: 5, sha256: "2".into() };
        assert_eq!(tree_hash(&[a.clone(), b.clone()]), tree_hash(&[b, a]));
    }
}
