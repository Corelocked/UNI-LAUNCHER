//! Official Minecraft: Java Edition key art per version.
//!
//! * Covers: the square image Mojang attaches to each version's patch notes
//!   in the launcher content feed (`launchercontent.mojang.com`), the same
//!   feed the official Minecraft Launcher shows.
//! * Heroes: the wide share image (`og:image`) of the version's article on
//!   minecraft.net, falling back to the square image.
//!
//! A version without its own entry (e.g. `26.3.1`, or a modded instance on
//! an old patch) uses the newest release at or below it.

use crate::RunCtx;
use serde::Deserialize;
use std::collections::HashMap;
use tokio::sync::{Mutex, OnceCell};
use ugl_core::ArtKind;

const FEED: &str = "https://launchercontent.mojang.com/v2/javaPatchNotes.json";
const FEED_BASE: &str = "https://launchercontent.mojang.com";
const ARTICLE_BASE: &str = "https://www.minecraft.net/en-us/article/minecraft-java-edition-";
const ART_PREFIX: &str = "https://www.minecraft.net/content/dam/";
const MAX_PAGE: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Note {
    pub version: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub image: Option<NoteImage>,
    #[serde(default)]
    pub date: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct NoteImage {
    pub url: String,
}

#[derive(Deserialize)]
struct Feed {
    entries: Vec<Note>,
}

/// Per-run cache: the feed is fetched once, each article page at most once.
#[derive(Default)]
pub(crate) struct McCache {
    notes: OnceCell<Option<Vec<Note>>>,
    heroes: Mutex<HashMap<String, Option<String>>>,
    /// Official page → its candidate share images (see `ArtRef::PageImage`).
    pub(crate) pages: Mutex<HashMap<String, Vec<String>>>,
}

/// The image URL for a version (`None` = latest release) and art slot.
pub(crate) async fn image_url(ctx: &RunCtx, version: Option<&str>, kind: ArtKind) -> Result<Option<String>, String> {
    if kind == ArtKind::Logo {
        return Ok(None);
    }
    let notes = ctx.mc.notes.get_or_init(|| load_feed(&ctx.http)).await;
    let Some(notes) = notes else { return Err("Minecraft patch notes unavailable".into()) };
    let Some(note) = pick(notes, version) else { return Ok(None) };
    let square = note.image.as_ref().map(|i| format!("{FEED_BASE}{}", i.url));
    if kind == ArtKind::Hero
        && note.kind == "release"
        && let Some(wide) = article_image(ctx, &note.version).await
    {
        return Ok(Some(wide));
    }
    Ok(square)
}

async fn load_feed(http: &reqwest::Client) -> Option<Vec<Note>> {
    let result = async {
        let resp =
            http.get(FEED).send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?;
        let feed: Feed = resp.json().await.map_err(|e| e.to_string())?;
        Ok::<_, String>(feed.entries)
    }
    .await;
    match result {
        Ok(mut entries) => {
            // Newest first, regardless of feed order.
            entries.sort_by(|a, b| b.date.cmp(&a.date));
            Some(entries)
        }
        Err(e) => {
            tracing::warn!("Minecraft patch notes: {e}");
            None
        }
    }
}

/// `og:image` of the version's minecraft.net article (cached per version).
async fn article_image(ctx: &RunCtx, version: &str) -> Option<String> {
    if let Some(hit) = ctx.mc.heroes.lock().await.get(version) {
        return hit.clone();
    }
    let url = format!("{ARTICLE_BASE}{}", version.replace('.', "-"));
    let found = async {
        let resp = ctx.http.get(&url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body = resp.bytes().await.ok()?;
        let html = std::str::from_utf8(&body[..body.len().min(MAX_PAGE)]).ok()?;
        og_image(html).filter(|u| u.starts_with(ART_PREFIX))
    }
    .await;
    ctx.mc.heroes.lock().await.insert(version.to_string(), found.clone());
    found
}

pub(crate) fn og_image(html: &str) -> Option<String> {
    let at = html.find("property=\"og:image\"")?;
    // The content attribute may come before or after the property attribute.
    let tag_start = html[..at].rfind('<')?;
    let tag_end = at + html[at..].find('>')?;
    let tag = &html[tag_start..tag_end];
    let c = tag.find("content=\"")? + "content=\"".len();
    let value = &tag[c..c + tag[c..].find('"')?];
    Some(value.replace("&amp;", "&").replace(' ', "%20"))
}

/// Numeric parts of a release version (`"1.21.11"` → `[1, 21, 11]`).
fn parse(v: &str) -> Option<Vec<u32>> {
    let parts: Option<Vec<u32>> = v.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty())
}

pub(crate) fn pick<'a>(notes: &'a [Note], version: Option<&str>) -> Option<&'a Note> {
    let with_image = |n: &&Note| n.image.is_some();
    let releases = || notes.iter().filter(|n| n.kind == "release").filter(with_image);
    let Some(want) = version.map(str::trim).filter(|v| !v.is_empty()) else {
        return releases().next();
    };
    if let Some(exact) = notes.iter().filter(with_image).find(|n| n.version == want) {
        return Some(exact);
    }
    let target = parse(want)?;
    releases()
        .filter_map(|n| parse(&n.version).map(|p| (p, n)))
        .filter(|(p, _)| *p <= target)
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, n)| n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(version: &str, kind: &str, date: &str) -> Note {
        Note {
            version: version.into(),
            kind: kind.into(),
            image: Some(NoteImage { url: format!("/v2/images/{version}.jpg") }),
            date: date.into(),
        }
    }

    #[test]
    fn picks_exact_then_nearest_older_release() {
        let notes = vec![
            note("26.4-rc-1", "snapshot", "2026-12-01"),
            note("26.3", "release", "2026-09-15"),
            note("26.2", "release", "2026-06-01"),
            note("1.21.11", "release", "2025-12-01"),
            note("1.21.10", "release", "2025-10-01"),
        ];
        assert_eq!(pick(&notes, None).unwrap().version, "26.3", "latest release");
        assert_eq!(pick(&notes, Some("26.2")).unwrap().version, "26.2");
        assert_eq!(pick(&notes, Some("26.3.1")).unwrap().version, "26.3");
        assert_eq!(pick(&notes, Some("1.21.12")).unwrap().version, "1.21.11");
        assert_eq!(pick(&notes, Some("26.4-rc-1")).unwrap().version, "26.4-rc-1", "snapshots by exact match");
        assert!(pick(&notes, Some("1.8.9")).is_none(), "older than the feed");
        assert!(pick(&notes, Some("26w14a")).is_none());
        // 1.21.2 sorts below 1.21.10 numerically, not as text
        assert_eq!(pick(&notes, Some("1.21.10")).unwrap().version, "1.21.10");
    }

    #[test]
    fn reads_og_image() {
        let html = r#"<head><meta name="x"/><meta property="og:image" content="https://www.minecraft.net/content/dam/a/26.1_1170x500.jpg"/></head>"#;
        assert_eq!(og_image(html).unwrap(), "https://www.minecraft.net/content/dam/a/26.1_1170x500.jpg");
        let swapped =
            r#"<meta content="https://www.minecraft.net/content/dam/b/1.21.10 1170x500.jpg" property="og:image">"#;
        assert_eq!(og_image(swapped).unwrap(), "https://www.minecraft.net/content/dam/b/1.21.10%201170x500.jpg");
        assert!(og_image("<html></html>").is_none());
    }

    /// Hits Mojang's servers; run with `--ignored`.
    #[tokio::test]
    #[ignore = "network"]
    async fn resolves_live_minecraft_art() {
        let http = reqwest::Client::builder().user_agent("UniLauncher-test").build().unwrap();
        let ctx = RunCtx {
            http,
            sgdb_key: None,
            steam_assets: Default::default(),
            steam_title_ids: Default::default(),
            sgdb_ids: Default::default(),
            mc: Default::default(),
        };
        let cover = image_url(&ctx, Some("26.3"), ArtKind::Cover).await.unwrap().unwrap();
        let hero = image_url(&ctx, Some("26.3"), ArtKind::Hero).await.unwrap().unwrap();
        eprintln!("{cover}\n{hero}");
        assert!(cover.starts_with(FEED_BASE));
        assert!(hero.starts_with(ART_PREFIX), "{hero}");
    }
}
