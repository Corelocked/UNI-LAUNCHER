//! Store images are fetched here and served to the webview from disk, so the
//! UI keeps its strict content policy and never talks to store CDNs itself.

use crate::{StoreFeed, StoreItem};
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Image hosts the stores use. Anything else in a feed is ignored.
const ALLOWED_HOST_SUFFIXES: [&str; 3] = ["steamstatic.com", "epicgames.com", "unrealengine.com"];
const MAX_WIDTH: u32 = 960;
const MAX_BYTES: usize = 12 * 1024 * 1024;
const CONCURRENCY: usize = 6;

fn allowed(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str()
                .is_some_and(|h| ALLOWED_HOST_SUFFIXES.iter().any(|s| h == *s || h.ends_with(&format!(".{s}"))))
    })
}

fn file_for(dir: &Path, url: &str) -> PathBuf {
    let hash = Sha1::digest(url.as_bytes());
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    dir.join(format!("{hex}.webp"))
}

fn encode(bytes: &[u8], out: &Path) -> Result<(), String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("decode: {e}"))?;
    let img = if img.width() > MAX_WIDTH {
        img.resize(MAX_WIDTH, u32::MAX, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgb = img.to_rgb8();
    let webp = webp::Encoder::from_rgb(&rgb, rgb.width(), rgb.height()).encode(80.0).to_vec();
    let tmp = out.with_extension("tmp");
    std::fs::write(&tmp, &webp).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, out).map_err(|e| e.to_string())
}

async fn download(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let resp = http.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    if resp.content_length().is_some_and(|n| n as usize > MAX_BYTES) {
        return Err("image too large".into());
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("image too large".into());
    }
    Ok(bytes.to_vec())
}

/// Download (once) and attach a local image to every item, then delete
/// images no longer used by the feed.
pub async fn cache_images(http: &reqwest::Client, feed: &mut StoreFeed, dir: &Path) {
    let items = feed.free.iter_mut().chain(feed.steam.iter_mut().flat_map(|s| s.items.iter_mut()));
    let Some(keep) = cache_item_images(http, items, dir).await else {
        return;
    };
    // Prune images of items that left the feed.
    if let Ok(mut entries) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "webp" || e == "tmp") && !keep.contains(&path) {
                let _ = tokio::fs::remove_file(&path).await;
            }
        }
    }
}

/// Delete cached images not used for `max_age` (for caches that are not
/// tied to one feed, like search results).
pub async fn prune_images(dir: &Path, max_age: std::time::Duration) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let old = entry
            .metadata()
            .await
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if old {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}

/// Download (once) and attach a local image to each item. Returns the files
/// the items use, or `None` when the folder can't be created.
pub async fn cache_item_images<'a>(
    http: &reqwest::Client,
    items: impl Iterator<Item = &'a mut StoreItem>,
    dir: &Path,
) -> Option<HashSet<PathBuf>> {
    if let Err(e) = tokio::fs::create_dir_all(dir).await {
        tracing::warn!("store image dir: {e}");
        return None;
    }
    let mut wanted: Vec<(String, PathBuf)> = Vec::new();
    let mut slots: Vec<(&mut Option<String>, PathBuf)> = Vec::new();
    for item in items {
        let Some(url) = item.image_url.as_deref().filter(|u| allowed(u)) else {
            continue;
        };
        let path = file_for(dir, url);
        if !wanted.iter().any(|(_, p)| *p == path) {
            wanted.push((url.to_string(), path.clone()));
        }
        slots.push((&mut item.image, path));
    }

    let limit = Arc::new(Semaphore::new(CONCURRENCY));
    let mut set = tokio::task::JoinSet::new();
    for (url, path) in &wanted {
        if path.exists() {
            continue;
        }
        let (url, path) = (url.clone(), path.clone());
        let (http, limit) = (http.clone(), Arc::clone(&limit));
        set.spawn(async move {
            let _permit = limit.acquire_owned().await;
            let result = match download(&http, &url).await {
                Ok(bytes) => tokio::task::spawn_blocking(move || encode(&bytes, &path))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string())),
                Err(e) => Err(e),
            };
            if let Err(e) = result {
                tracing::debug!("store image {url}: {e}");
            }
        });
    }
    while set.join_next().await.is_some() {}

    for (slot, path) in slots {
        if path.exists() {
            *slot = Some(path.to_string_lossy().into_owned());
        }
    }
    Some(wanted.into_iter().map(|(_, p)| p).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_store_cdns_over_https() {
        assert!(allowed("https://shared.akamai.steamstatic.com/a/b.jpg?t=1"));
        assert!(allowed("https://cdn1.epicgames.com/offer/x"));
        assert!(!allowed("http://cdn1.epicgames.com/offer/x"));
        assert!(!allowed("https://evil-epicgames.com/x"));
        assert!(!allowed("https://epicgames.com.evil.net/x"));
        assert!(!allowed("file:///C:/x.png"));
    }
}
