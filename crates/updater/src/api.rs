//! HoYoPlay's public build API and the update plan made from it.

use crate::engine::staged_size;
use crate::manifest::{self, File};
use crate::{Error, Job, Origin, Plan, Result};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const API_TIMEOUT: Duration = Duration::from_secs(30);
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(120);
/// Star Rail's is 15 MB; this only stops runaway responses.
const MAX_MANIFEST: usize = 512 << 20;

/// Where a game's builds are listed.
#[derive(Debug, Clone)]
pub struct Source {
    /// `getGameBranches` URL of the game's region.
    pub branches_url: String,
    /// The game's name in it, e.g. `hkrpg_global`.
    pub biz: String,
}

impl Source {
    fn build_url(&self) -> Result<&'static str> {
        let host = url::Url::parse(&self.branches_url).ok().and_then(|u| u.host_str().map(str::to_string));
        match host.as_deref() {
            Some("sg-hyp-api.hoyoverse.com") => {
                Ok("https://sg-public-api.hoyoverse.com/downloader/sophon_chunk/api/getBuild")
            }
            Some("hyp-api.mihoyo.com") => Ok("https://api-takumi.mihoyo.com/downloader/sophon_chunk/api/getBuild"),
            _ => Err(Error::Unsupported("this game's region has no known download server".into())),
        }
    }
}

#[derive(Deserialize)]
struct Envelope<T> {
    retcode: i64,
    #[serde(default)]
    message: String,
    data: Option<T>,
}

#[derive(Deserialize)]
struct Branches {
    game_branches: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    game: Game,
    main: Option<Branch>,
}

#[derive(Deserialize)]
struct Game {
    biz: String,
}

#[derive(Deserialize)]
struct Branch {
    package_id: String,
    branch: String,
    /// Part of the public listing, not a user's credential.
    password: String,
    tag: String,
}

#[derive(Deserialize)]
pub(crate) struct Build {
    pub tag: String,
    pub manifests: Vec<Category>,
}

/// One part of a build: the game itself or a voice pack.
#[derive(Deserialize, Clone)]
pub(crate) struct Category {
    pub matching_field: String,
    manifest: ManifestId,
    chunk_download: Download,
    manifest_download: Download,
}

#[derive(Deserialize, Clone)]
struct ManifestId {
    id: String,
    /// MD5 of the uncompressed manifest.
    checksum: String,
}

#[derive(Deserialize, Clone)]
struct Download {
    #[serde(default)]
    encryption: i64,
    #[serde(default)]
    compression: i64,
    url_prefix: String,
    #[serde(default)]
    url_suffix: String,
}

impl Download {
    /// Only zstd over HTTPS without extra encryption is understood.
    fn check(&self) -> Result<()> {
        if self.encryption != 0 || self.compression != 1 || !self.url_prefix.starts_with("https://") {
            return Err(Error::Unsupported("the download format of this version is new".into()));
        }
        Ok(())
    }
}

/// Work out the update of the game in `dir` from version `installed` to the
/// current one. Reads the network and the folder; changes nothing.
pub async fn plan(http: &reqwest::Client, source: &Source, dir: &Path, installed: &str) -> Result<Plan> {
    let branches: Branches = get_json(http, &source.branches_url, &[]).await?;
    let branch = branches
        .game_branches
        .into_iter()
        .filter(|e| e.game.biz == source.biz)
        .find_map(|e| e.main)
        .ok_or_else(|| Error::Unsupported("HoYoPlay doesn't list this game".into()))?;
    if !ugl_core::is_newer_version(&branch.tag, installed) {
        return Err(Error::Server(format!("version {installed} is already the newest")));
    }
    let new = build(http, source, &branch, None).await?;
    let old = build(http, source, &branch, Some(installed)).await.map_err(|e| match e {
        Error::Server(_) => Error::Unsupported(format!("version {installed} is too old to update from")),
        other => other,
    })?;
    if new.tag != branch.tag || old.tag != installed {
        return Err(Error::Unsupported(format!("the server has no build for {installed} → {}", branch.tag)));
    }

    let mut sets = Vec::new();
    for category in &new.manifests {
        // A part this code knows nothing about could be one the game needs.
        let Some(previous) = old.manifests.iter().find(|c| c.matching_field == category.matching_field) else {
            return Err(Error::Unsupported("this version adds a new kind of download".into()));
        };
        category.chunk_download.check()?;
        let old_files = fetch_manifest(http, previous).await?;
        // Voice packs are optional: update the ones that are installed.
        let present = old_files.iter().filter(|f| size_on_disk(dir, &f.name) == Some(f.size)).count();
        if category.matching_field == "game" {
            if present * 2 < old_files.len() {
                return Err(Error::Unsupported(format!("the installed files don't look like version {installed}")));
            }
        } else if present == 0 {
            continue;
        }
        let new_files = fetch_manifest(http, category).await?;
        let url = Arc::new((category.chunk_download.url_prefix.clone(), category.chunk_download.url_suffix.clone()));
        sets.push((old_files, new_files, url));
    }
    let (dir, from, to) = (dir.to_path_buf(), old.tag, new.tag);
    tokio::task::spawn_blocking(move || compare(&dir, sets, from, to)).await.map_err(|e| Error::Io(e.to_string()))?
}

fn size_on_disk(dir: &Path, name: &str) -> Option<u64> {
    std::fs::metadata(dir.join(name)).ok().filter(|m| m.is_file()).map(|m| m.len())
}

pub(crate) type FileSet = (Vec<File>, Vec<File>, Arc<(String, String)>);

pub(crate) fn compare(dir: &Path, sets: Vec<FileSet>, from: String, to: String) -> Result<Plan> {
    // Windows file names ignore case.
    let key = |name: &str| name.to_lowercase();
    let mut old: HashMap<String, File> = HashMap::new();
    let mut new: HashMap<String, (File, Arc<(String, String)>)> = HashMap::new();
    for (old_files, new_files, url) in sets {
        old.extend(old_files.into_iter().map(|f| (key(&f.name), f)));
        for f in new_files {
            match new.get(&key(&f.name)) {
                Some((other, _)) if other.md5 != f.md5 => {
                    return Err(Error::Server(format!("unexpected build manifest: two versions of {}", f.name)));
                }
                _ => new.insert(key(&f.name), (f, Arc::clone(&url))),
            };
        }
    }

    // Old files that are intact (by size; content is checked when read).
    let intact: HashSet<&String> =
        old.iter().filter(|(_, f)| size_on_disk(dir, &f.name) == Some(f.size)).map(|(k, _)| k).collect();
    let mut available: HashMap<(&str, u64), (&str, u64)> = HashMap::new();
    for k in &intact {
        let f = &old[*k];
        available.extend(f.chunks.iter().map(|c| ((c.md5.as_str(), c.size), (f.name.as_str(), c.offset))));
    }

    let mut plan = Plan { from, to, files: Vec::new(), delete: Vec::new(), download_bytes: 0, disk_bytes: 0 };
    for (k, (file, url)) in &new {
        if let Some(previous) = old.get(k) {
            if intact.contains(k) && previous.md5 == file.md5 {
                continue;
            }
            // Star Rail deletes finished story videos and voices to save space;
            // updating must not bring them back. Files next to the exe stay required.
            if file.name.contains('/') && !dir.join(&file.name).exists() {
                continue;
            }
        }
        let origins: Vec<Origin> = file
            .chunks
            .iter()
            .map(|c| match available.get(&(c.md5.as_str(), c.size)) {
                Some((name, offset)) => Origin::Installed { name: name.to_string(), offset: *offset },
                None => Origin::Download,
            })
            .collect();
        plan.disk_bytes += file.size.saturating_sub(staged_size(dir, &plan.to, file));
        plan.download_bytes += file
            .chunks
            .iter()
            .zip(&origins)
            .filter(|(_, o)| **o == Origin::Download)
            .map(|(c, _)| c.compressed_size)
            .sum::<u64>();
        plan.files.push(Job { file: file.clone(), origins, url: Arc::clone(url) });
    }
    plan.files.sort_by(|a, b| a.file.name.cmp(&b.file.name));
    plan.delete = old
        .iter()
        .filter(|(k, f)| !new.contains_key(*k) && dir.join(&f.name).is_file())
        .map(|(_, f)| f.name.clone())
        .collect();
    plan.delete.sort();
    Ok(plan)
}

async fn build(http: &reqwest::Client, source: &Source, branch: &Branch, tag: Option<&str>) -> Result<Build> {
    let mut query =
        vec![("branch", branch.branch.as_str()), ("package_id", &branch.package_id), ("password", &branch.password)];
    query.extend(tag.map(|t| ("tag", t)));
    get_json(http, source.build_url()?, &query).await
}

async fn fetch_manifest(http: &reqwest::Client, category: &Category) -> Result<Vec<File>> {
    let download = &category.manifest_download;
    download.check()?;
    let url = format!("{}/{}{}", download.url_prefix, category.manifest.id, download.url_suffix);
    let body = get(http.get(&url).timeout(MANIFEST_TIMEOUT)).await?;
    let checksum = category.manifest.checksum.to_ascii_lowercase();
    tokio::task::spawn_blocking(move || {
        let data = zstd::bulk::decompress(&body, MAX_MANIFEST)
            .map_err(|e| Error::Server(format!("unreadable build manifest: {e}")))?;
        if crate::engine::md5_hex(&data) != checksum {
            return Err(Error::Server("the build manifest arrived damaged".into()));
        }
        manifest::parse(&data)
    })
    .await
    .map_err(|e| Error::Io(e.to_string()))?
}

async fn get_json<T: DeserializeOwned>(http: &reqwest::Client, url: &str, query: &[(&str, &str)]) -> Result<T> {
    let body = get(http.get(url).query(query).timeout(API_TIMEOUT)).await?;
    let reply: Envelope<T> =
        serde_json::from_slice(&body).map_err(|e| Error::Server(format!("unexpected reply from HoYoPlay: {e}")))?;
    match reply.data {
        Some(data) if reply.retcode == 0 => Ok(data),
        _ => Err(Error::Server(format!("HoYoPlay answered: {} ({})", reply.message, reply.retcode))),
    }
}

/// Network errors without the URL: its query holds the listing's parameters.
pub(crate) async fn get(request: reqwest::RequestBuilder) -> Result<Vec<u8>> {
    let failed = |e: reqwest::Error| Error::Network(e.without_url().to_string());
    let response = request.send().await.map_err(failed)?.error_for_status().map_err(failed)?;
    Ok(response.bytes().await.map_err(failed)?.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Progress, engine};

    /// Real servers and a real, up-to-date install (only read):
    /// `UGL_GAME_DIR=... UGL_GAME_BIZ=hkrpg_global cargo test -p ugl-updater -- --ignored --nocapture`
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs the network and an installed game"]
    async fn matches_a_real_install() {
        let game = std::path::PathBuf::from(std::env::var("UGL_GAME_DIR").unwrap());
        let source = Source {
            branches_url: "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getGameBranches?launcher_id=VYTpXlbWo8"
                .into(),
            biz: std::env::var("UGL_GAME_BIZ").unwrap(),
        };
        let http = reqwest::Client::new();
        let branches: Branches = get_json(&http, &source.branches_url, &[]).await.unwrap();
        let branch =
            branches.game_branches.into_iter().filter(|e| e.game.biz == source.biz).find_map(|e| e.main).unwrap();
        let build = build(&http, &source, &branch, None).await.unwrap();

        let mut sample = Vec::new();
        for category in &build.manifests {
            let files = fetch_manifest(&http, category).await.unwrap();
            let wrong: Vec<_> = files.iter().filter(|f| size_on_disk(&game, &f.name) != Some(f.size)).collect();
            let used = wrong.len() < files.len();
            println!(
                "{}: {} files, {} not as listed, installed: {used}",
                category.matching_field,
                files.len(),
                wrong.len()
            );
            let absent: Vec<_> = wrong.iter().filter(|f| !game.join(&f.name).exists()).collect();
            println!("  {} absent, {} with another size", absent.len(), wrong.len() - absent.len());
            if let Ok(list) = std::fs::read_to_string(game.join("StarRail_Data/Persistent/DownloadBlacklist.json")) {
                let listed = absent.iter().filter(|f| list.contains(f.name.rsplit('/').next().unwrap())).count();
                println!("  {listed} of the absent ones were removed by the game itself");
            }
            println!("  lists pkg_version: {}", files.iter().any(|f| f.name.ends_with("pkg_version")));
            if used {
                let url =
                    Arc::new((category.chunk_download.url_prefix.clone(), category.chunk_download.url_suffix.clone()));
                let small: Vec<File> =
                    files.into_iter().filter(|f| (1..3_000_000).contains(&f.size)).step_by(29).take(60).collect();
                sample.push((Vec::new(), small, url));
            }
        }
        let count: usize = sample.iter().map(|s| s.1.len()).sum();
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("config.ini"), "game_version=0\n").unwrap();
        let plan = compare(temp.path(), sample, "0".into(), build.tag.clone()).unwrap();
        let progress = Progress::default();
        engine::download(&http, temp.path(), &plan, &progress).await.unwrap();
        assert_eq!(engine::install(temp.path(), Some(&plan)).unwrap(), build.tag);
        let (mut same, mut absent) = (0, 0);
        for name in plan.files.iter().map(|j| &j.file.name) {
            match std::fs::read(game.join(name)) {
                Ok(data) if data == std::fs::read(temp.path().join(name)).unwrap() => same += 1,
                Ok(_) => println!("differs: {name}"),
                Err(_) => absent += 1,
            }
        }
        println!("downloaded {count} files ({} bytes): {same} identical, {absent} removed", progress.bytes().0);
        assert_eq!(same + absent, count);
    }
}
