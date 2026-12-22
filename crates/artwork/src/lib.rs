//! Artwork pipeline.
//!
//! Takes jobs from the library's queue, resolves each origin in order
//! (local file / Steam 2× store assets → free Steam catalog match → SteamGridDB),
//! then downsizes with Lanczos3 and encodes to high-quality WebP in the app cache.
//!
//! Network use is bounded: at most `CONCURRENCY` downloads at once, Steam
//! asset lookups are batched 100 apps per request, failures back off.

mod minecraft;
mod process;
mod sources;

pub use process::{MAX_CUSTOM_BYTES, encode_background, encode_custom, thumb_path};

use serde::Serialize;

/// A candidate artwork returned by interactive online search (Steam / SteamGridDB).
#[derive(Debug, Clone, Serialize)]
pub struct ArtCandidate {
    pub url: String,
    pub thumb: String,
    pub source: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub label: Option<String>,
}

/// Public cover-art URL for a Steam app (one Store API request), used by
/// Discord presence when no cached image recorded its origin.
pub async fn steam_cover_url(http: &reqwest::Client, appid: u32) -> Option<String> {
    match sources::steam_assets(http, &[appid]).await {
        Ok(found) => found.get(&appid).and_then(|a| a.url(ArtKind::Cover)),
        Err(e) => {
            tracing::debug!(appid, "steam cover lookup failed: {e}");
            None
        }
    }
}

/// Search official Steam assets + SteamGridDB (when a key is set) for a game slot.
pub async fn search_artwork(
    http: &reqwest::Client,
    sgdb_key: Option<&str>,
    title: &str,
    steam_appid: Option<u32>,
    kind: ArtKind,
) -> std::result::Result<Vec<ArtCandidate>, String> {
    sources::search_candidates(http, sgdb_key, title, steam_appid, kind).await
}

/// Download a remote https image URL (for URL paste or interactive artwork selection).
pub async fn download_image(http: &reqwest::Client, url: &str) -> std::result::Result<Vec<u8>, String> {
    sources::download_image(http, url).await
}

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, Semaphore};
use ugl_core::library::{ArtJob, ArtOutcome, Library};
use ugl_core::secrets::keys::STEAMGRIDDB_API_KEY;
use ugl_core::{ArtKind, ArtRef, Result};

const CONCURRENCY: usize = 6;
const BATCH: usize = 48;

pub struct ArtworkWorker {
    library: Arc<Library>,
    http: reqwest::Client,
    out_dir: PathBuf,
}

/// Per-run lookup state shared by concurrent jobs.
pub(crate) struct RunCtx {
    pub http: reqwest::Client,
    pub sgdb_key: Option<String>,
    pub steam_assets: std::sync::RwLock<HashMap<u32, sources::SteamAssets>>,
    /// Normalized game title → Steam appid (free catalog lookup); `None` = not found.
    pub steam_title_ids: Mutex<HashMap<String, Option<u32>>>,
    /// SteamGridDB game ids by lookup key; `None` = not found.
    pub sgdb_ids: Mutex<HashMap<String, Option<u64>>>,
    pub mc: minecraft::McCache,
}

impl ArtworkWorker {
    pub fn new(library: Arc<Library>, cache_dir: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("UniLauncher/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .expect("reqwest client");
        Self { library, http, out_dir: cache_dir.join("art") }
    }

    /// Work through every pending job. `on_progress` is called after each
    /// batch with the number of images stored in it, so the UI can refresh.
    pub async fn run(&self, mut on_progress: impl FnMut(usize)) -> Result<usize> {
        tokio::fs::create_dir_all(&self.out_dir).await.map_err(|e| ugl_core::Error::io(&self.out_dir, e))?;
        let secrets = self.library.secrets();
        let sgdb_key = tokio::task::spawn_blocking(move || secrets.get(STEAMGRIDDB_API_KEY))
            .await
            .map_err(|e| ugl_core::Error::Task(e.to_string()))?
            .unwrap_or_else(|e| {
                tracing::warn!("could not read SteamGridDB key: {e}");
                None
            });
        let ctx = Arc::new(RunCtx {
            http: self.http.clone(),
            sgdb_key,
            steam_assets: Default::default(),
            steam_title_ids: Mutex::new(HashMap::new()),
            sgdb_ids: Mutex::new(HashMap::new()),
            mc: Default::default(),
        });

        let mut total = 0;
        loop {
            let jobs = self.library.art_jobs(BATCH).await?;
            if jobs.is_empty() {
                break;
            }
            // Resolve Steam hashed asset paths for this batch in bulk.
            let mut appids: Vec<u32> = {
                let known = ctx.steam_assets.read().expect("asset cache lock");
                jobs.iter()
                    .flat_map(|j| j.origins.iter())
                    .filter_map(|o| match o {
                        ArtRef::SteamStore { appid } if !known.contains_key(appid) => Some(*appid),
                        _ => None,
                    })
                    .collect()
            };
            appids.sort_unstable();
            appids.dedup();
            if !appids.is_empty() {
                match sources::steam_assets(&ctx.http, &appids).await {
                    Ok(found) => ctx.steam_assets.write().expect("asset cache lock").extend(found),
                    Err(e) => tracing::warn!("Steam asset lookup failed: {e}"),
                }
            }

            let results = self.process_batch(Arc::clone(&ctx), jobs).await;

            let stored = results.iter().filter(|(_, _, o)| matches!(o, ArtOutcome::Stored { .. })).count();
            self.library.art_finish(results).await?;
            total += stored;
            on_progress(stored);
        }
        Ok(total)
    }

    async fn process_batch(&self, ctx: Arc<RunCtx>, jobs: Vec<ArtJob>) -> Vec<(i64, ArtKind, ArtOutcome)> {
        let limit = Arc::new(Semaphore::new(CONCURRENCY));
        let mut set = tokio::task::JoinSet::new();
        for job in jobs {
            let ctx = Arc::clone(&ctx);
            let limit = Arc::clone(&limit);
            let out = self.out_dir.join(format!("{}-{}.webp", job.source_id, job.kind.as_str()));
            set.spawn(async move {
                let _permit = limit.acquire_owned().await;
                let outcome = run_job(&ctx, &job, out).await;
                (job.source_id, job.kind, outcome)
            });
        }
        let mut results = Vec::new();
        while let Some(res) = set.join_next().await {
            match res {
                Ok(r) => results.push(r),
                Err(e) => tracing::error!("artwork task panicked: {e}"),
            }
        }
        results
    }
}

async fn run_job(ctx: &RunCtx, job: &ArtJob, out: PathBuf) -> ArtOutcome {
    let mut transient: Option<String> = None;
    for origin in &job.origins {
        match sources::fetch(ctx, origin, job.kind).await {
            Ok(Some((bytes, remote_url))) => {
                let kind = job.kind;
                let path = out.clone();
                let done = tokio::task::spawn_blocking(move || process::encode_to(&bytes, kind, &path)).await;
                // Local Steam cache files have a public twin on Steam's CDN.
                let remote_url = remote_url.or_else(|| {
                    job.origins.iter().find_map(|o| match o {
                        ArtRef::SteamStore { appid } => sources::steam_asset_url(ctx, *appid, kind),
                        _ => None,
                    })
                });
                match done {
                    Ok(Ok(())) => {
                        return ArtOutcome::Stored { path: out, remote_url };
                    }
                    // Undecodable image: try the next origin.
                    Ok(Err(e)) => transient = Some(e),
                    Err(e) => transient = Some(e.to_string()),
                }
            }
            Ok(None) => {}
            Err(e) => transient = Some(e),
        }
    }
    match transient {
        Some(e) => ArtOutcome::Failed(e),
        None => ArtOutcome::Missing,
    }
}

#[cfg(test)]
mod live {
    #[tokio::test]
    #[ignore = "network"]
    async fn resolves_steam_cover_urls() {
        let http = reqwest::Client::new();
        for appid in [730, 3527290] {
            let url = super::steam_cover_url(&http, appid).await;
            println!("{appid}: {url:?}");
            assert!(url.is_some_and(|u| u.starts_with("https://") && u.len() <= 256));
        }
    }
}
