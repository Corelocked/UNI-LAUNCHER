//! Staging, verifying and installing files.

use crate::{Chunk, Error, File, Job, Origin, Plan, Progress, Result, STAGING_DIR, api, manifest};
use futures_util::stream::{self, StreamExt, TryStreamExt};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Files built at once, and chunks at once within each.
const FILES: usize = 4;
const CHUNKS: usize = 4;
const ATTEMPTS: u32 = 5;
const CHUNK_TIMEOUT: Duration = Duration::from_secs(90);

const JOURNAL: &str = "install.json";

/// Written once everything is staged; from then on the install must finish.
#[derive(Serialize, Deserialize)]
struct Journal {
    version: String,
    files: Vec<String>,
    delete: Vec<String>,
}

fn staging(dir: &Path) -> PathBuf {
    dir.join(STAGING_DIR)
}

/// Verified files live in `<version>/files`, unfinished ones in `<version>/parts`.
fn finished(dir: &Path, version: &str, name: &str) -> PathBuf {
    staging(dir).join(version).join("files").join(name)
}

fn part(dir: &Path, version: &str, name: &str) -> PathBuf {
    staging(dir).join(version).join("parts").join(name)
}

/// Bytes of `file` already taking up space in the staging folder.
pub(crate) fn staged_size(dir: &Path, version: &str, file: &File) -> u64 {
    let len = |p: PathBuf| fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    len(finished(dir, version, &file.name)).max(len(part(dir, version, &file.name))).min(file.size)
}

pub(crate) fn md5_hex(data: &[u8]) -> String {
    hex(Md5::digest(data).as_slice())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(32), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Error::Io(e.to_string()))?
}

/// Whether the game's files can be replaced right now: it isn't running and
/// this user may write to its folder. Changes nothing.
pub fn check_ready(dir: &Path) -> Result<()> {
    let probe = staging(dir).join("probe");
    fs::create_dir_all(staging(dir))
        .and_then(|()| fs::write(&probe, b""))
        .and_then(|()| fs::remove_file(&probe))
        .map_err(|e| match e.kind() {
            ErrorKind::PermissionDenied => Error::NotWritable(dir.to_path_buf()),
            _ => Error::io(dir, e),
        })?;
    for entry in fs::read_dir(dir).map_err(|e| Error::io(dir, e))?.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("exe")) {
            continue;
        }
        // Windows refuses write access to a running program.
        if let Err(e) = fs::OpenOptions::new().write(true).open(&path) {
            return Err(match e.raw_os_error() {
                Some(32) => Error::GameRunning,
                _ if e.kind() == ErrorKind::PermissionDenied => Error::NotWritable(dir.to_path_buf()),
                _ => Error::io(&path, e),
            });
        }
    }
    Ok(())
}

/// Throw away everything downloaded for an update. Refused once installing
/// has begun: the game would be left half updated.
pub fn discard(dir: &Path) -> Result<()> {
    if pending_install(dir).is_some() {
        return Err(Error::Io("the update is already being installed; resume it to finish".into()));
    }
    remove_staging(dir)
}

fn remove_staging(dir: &Path) -> Result<()> {
    match fs::remove_dir_all(staging(dir)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(Error::io(&staging(dir), e)),
        _ => Ok(()),
    }
}

/// The version an interrupted install was bringing, if there is one.
pub fn pending_install(dir: &Path) -> Option<String> {
    read_journal(dir).map(|j| j.version)
}

fn read_journal(dir: &Path) -> Option<Journal> {
    serde_json::from_slice(&fs::read(staging(dir).join(JOURNAL)).ok()?).ok()
}

/// Build every new and changed file in the staging folder. Safe to stop and
/// call again: finished files and good chunks are kept.
pub async fn download(http: &reqwest::Client, dir: &Path, plan: &Plan, progress: &Progress) -> Result<()> {
    drop_other_versions(dir, &plan.to)?;
    progress.add_total(plan.download_bytes);
    // Futures are made up front: a closure inside the stream would make the
    // whole download unusable in a spawned task (rust-lang/rust#102211).
    let files: Vec<_> = plan.files.iter().map(|job| build(http, dir, &plan.to, job, progress)).collect();
    stream::iter(files).buffer_unordered(FILES).try_collect::<()>().await
}

/// A newer version came out while an older download was paused.
fn drop_other_versions(dir: &Path, keep: &str) -> Result<()> {
    for entry in fs::read_dir(staging(dir)).into_iter().flatten().flatten() {
        if entry.path().is_dir() && entry.file_name() != keep {
            fs::remove_dir_all(entry.path()).map_err(|e| Error::io(&entry.path(), e))?;
        }
    }
    Ok(())
}

async fn build(http: &reqwest::Client, dir: &Path, version: &str, job: &Job, progress: &Progress) -> Result<()> {
    progress.check()?;
    let file = &job.file;
    let (done, part) = (finished(dir, version, &file.name), part(dir, version, &file.name));
    if fs::metadata(&done).is_ok_and(|m| m.len() == file.size) {
        let sizes = file.chunks.iter().zip(&job.origins);
        progress.add_done(sizes.filter(|(_, o)| **o == Origin::Download).map(|(c, _)| c.compressed_size).sum());
        return Ok(());
    }
    let resuming = {
        let (part, size) = (part.clone(), file.size);
        blocking(move || {
            let create = || {
                fs::create_dir_all(part.parent().expect("inside staging"))?;
                let existed = part.is_file();
                let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&part)?;
                f.set_len(size)?;
                Ok(existed)
            };
            create().map_err(|e| Error::io(&part, e))
        })
        .await?
    };
    let chunks: Vec<_> = file
        .chunks
        .iter()
        .zip(&job.origins)
        .map(|(chunk, origin)| place_chunk(http, dir, &part, job, chunk, origin, resuming, progress))
        .collect();
    stream::iter(chunks).buffer_unordered(CHUNKS).try_collect::<()>().await?;

    let (expected, name) = (file.md5.clone(), file.name.clone());
    blocking(move || {
        if file_md5(&part).map_err(|e| Error::io(&part, e))? != expected {
            // Start this file over next time instead of failing forever.
            let _ = fs::remove_file(&part);
            return Err(Error::Server(format!("{name} didn't match its checksum; try again")));
        }
        fs::create_dir_all(done.parent().expect("inside staging"))
            .and_then(|()| fs::rename(&part, &done))
            .map_err(|e| Error::io(&done, e))
    })
    .await
}

#[allow(clippy::too_many_arguments)]
async fn place_chunk(
    http: &reqwest::Client,
    dir: &Path,
    part: &Path,
    job: &Job,
    chunk: &Chunk,
    origin: &Origin,
    resuming: bool,
    progress: &Progress,
) -> Result<()> {
    progress.check()?;
    let local = {
        let (chunk, part) = (chunk.clone(), part.to_path_buf());
        let installed = match origin {
            Origin::Installed { name, offset } => Some((dir.join(name), *offset)),
            Origin::Download => None,
        };
        blocking(move || {
            if resuming && read_chunk(&part, chunk.offset, &chunk).is_some() {
                return Ok(true);
            }
            let Some(data) = installed.and_then(|(path, offset)| read_chunk(&path, offset, &chunk)) else {
                return Ok(false);
            };
            write_at(&part, chunk.offset, &data).map(|()| true)
        })
        .await?
    };
    if local {
        if *origin == Origin::Download {
            progress.add_done(chunk.compressed_size);
        }
        return Ok(());
    }
    if *origin != Origin::Download {
        // The installed file turned out to be modified: fetch it after all.
        progress.add_total(chunk.compressed_size);
    }

    let url = format!("{}/{}{}", job.url.0, chunk.id, job.url.1);
    let mut attempt = 1;
    let data = loop {
        progress.check()?;
        let result = match api::get(http.get(&url).timeout(CHUNK_TIMEOUT)).await {
            Ok(body) => {
                let chunk = chunk.clone();
                blocking(move || unpack(&body, &chunk)).await
            }
            Err(e) => Err(e),
        };
        match result {
            Ok(data) => break data,
            Err(e) if attempt == ATTEMPTS => return Err(e),
            Err(e) => {
                tracing::info!("chunk {} attempt {attempt}: {e}", chunk.id);
                tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
                attempt += 1;
            }
        }
    };
    let (part, offset) = (part.to_path_buf(), chunk.offset);
    blocking(move || write_at(&part, offset, &data)).await?;
    progress.add_done(chunk.compressed_size);
    Ok(())
}

fn unpack(body: &[u8], chunk: &Chunk) -> Result<Vec<u8>> {
    let damaged = || Error::Network("a piece arrived damaged".into());
    let data = zstd::bulk::decompress(body, chunk.size as usize).map_err(|_| damaged())?;
    if data.len() as u64 != chunk.size || md5_hex(&data) != chunk.md5 {
        return Err(damaged());
    }
    Ok(data)
}

/// The chunk's bytes at `offset` of a local file, only if they are right.
fn read_chunk(path: &Path, offset: u64, chunk: &Chunk) -> Option<Vec<u8>> {
    let mut f = fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut data = vec![0; chunk.size as usize];
    f.read_exact(&mut data).ok()?;
    (md5_hex(&data) == chunk.md5).then_some(data)
}

fn write_at(path: &Path, offset: u64, data: &[u8]) -> Result<()> {
    let write = || {
        let mut f = fs::OpenOptions::new().write(true).open(path)?;
        f.seek(SeekFrom::Start(offset))?;
        f.write_all(data)
    };
    write().map_err(|e| Error::io(path, e))
}

fn file_md5(path: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(path)?;
    let mut hash = Md5::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(hex(hash.finalize().as_slice())),
            n => hash.update(&buf[..n]),
        }
    }
}

/// Put the staged files into place. With `plan`, starts installing it (after
/// [`download`] succeeded); without, finishes an interrupted install. Blocking.
/// Returns the version now installed.
pub fn install(dir: &Path, plan: Option<&Plan>) -> Result<String> {
    check_ready(dir)?;
    let journal = match (read_journal(dir), plan) {
        (Some(journal), _) => journal,
        (None, Some(plan)) => {
            if let Some(missing) = plan.files.iter().find(|j| !finished(dir, &plan.to, &j.file.name).is_file()) {
                return Err(Error::Io(format!("{} wasn't downloaded", missing.file.name)));
            }
            let journal = Journal {
                version: plan.to.clone(),
                files: plan.files.iter().map(|j| j.file.name.clone()).collect(),
                delete: plan.delete.clone(),
            };
            let path = staging(dir).join(JOURNAL);
            replace_file(&path, &serde_json::to_vec(&journal).map_err(|e| Error::Io(e.to_string()))?)?;
            journal
        }
        (None, None) => return Err(Error::Io("there is no update to install".into())),
    };
    // The journal is a file anyone could edit; hold it to the same rules.
    if let Some(bad) = journal.files.iter().chain(&journal.delete).find(|n| !manifest::safe_name(n)) {
        return Err(Error::Io(format!("unsafe file name {bad:?} in the update")));
    }
    for name in &journal.files {
        let (from, to) = (finished(dir, &journal.version, name), dir.join(name));
        // Already moved before an interruption.
        if !from.is_file() && to.is_file() {
            continue;
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        retry(|| fs::rename(&from, &to)).map_err(|e| Error::io(&to, e))?;
    }
    for name in &journal.delete {
        let path = dir.join(name);
        match retry(|| fs::remove_file(&path)) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(Error::io(&path, e)),
            _ => {}
        }
    }
    set_version(dir, &journal.version)?;
    remove_staging(dir)?;
    Ok(journal.version)
}

/// Virus scanners and the indexer hold files for a moment.
fn retry(mut f: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    for wait in [50, 200, 800, 2000] {
        match f() {
            Err(e) if e.kind() != ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(wait)),
            other => return other,
        }
    }
    f()
}

/// Write a file so it is either complete or unchanged.
fn replace_file(path: &Path, data: &[u8]) -> Result<()> {
    let temp = path.with_extension("ugl-tmp");
    let write = || {
        let mut f = fs::File::create(&temp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        retry(|| fs::rename(&temp, path))
    };
    write().map_err(|e| Error::io(path, e))
}

/// Record the new version where HoYoPlay keeps it, leaving the rest as it is.
fn set_version(dir: &Path, version: &str) -> Result<()> {
    let path = dir.join("config.ini");
    let text = fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?;
    let mut found = false;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let end = &line[line.trim_end_matches(['\r', '\n']).len()..];
        if line.split_once('=').is_some_and(|(key, _)| key.trim() == "game_version") {
            found = true;
            out.push_str("game_version=");
            out.push_str(version);
            out.push_str(end);
        } else {
            out.push_str(line);
        }
    }
    if !found {
        return Err(Error::Io(format!("{} has no game version", path.display())));
    }
    replace_file(&path, out.as_bytes())
}

#[cfg(test)]
mod tests;
