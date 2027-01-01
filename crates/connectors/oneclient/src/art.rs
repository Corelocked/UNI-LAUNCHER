//! Minecraft version key art from OneClient's local image cache.
//!
//! OneClient shows one piece of official update art per Minecraft version
//! ("Wilderness Bound" for 26.3, ...). It keeps the version → image map in
//! `<data_dir>/metadata/caches/version-arts.json` and the full-size images
//! (2048-3840 px) in `metadata/caches/images/<sha1 of the image URL>.source`.
//!
//! We only read those files: nothing is downloaded from Polyfrost, and when
//! OneClient (or an image) is missing the caller's other sources are used.

use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use ugl_core::{ArtHints, ArtRef};

/// Prefix OneClient joins with the paths in `version-arts.json`.
const IMAGE_BASE: &str = "https://data-v2.polyfrost.org";

/// The cached art for `mc_version` (`None` = the newest version), if OneClient
/// is installed and has the image cached.
pub fn cached_version_art(mc_version: Option<&str>) -> Option<PathBuf> {
    let data_dir = super::default_config_dir().and_then(|c| super::read_data_dir(&c))?;
    version_art_in(&data_dir, mc_version)
}

/// Art for a Minecraft instance of any launcher: the modpack's own images
/// first, then the key art of its Minecraft version. Instance names are
/// arbitrary, so they are never searched for.
pub fn instance_art(mc_version: Option<String>, mut cover: Vec<ArtRef>, mut hero: Vec<ArtRef>) -> ArtHints {
    // OneClient's full-size copy of the version's update art, when installed.
    let cached = cached_version_art(mc_version.as_deref()).map(|path| ArtRef::File { path });
    let sgdb = ArtRef::SteamGridDb { title: "Minecraft".into(), steam_appid: None };
    let fallback: Vec<ArtRef> =
        cached.into_iter().chain([ArtRef::MinecraftVersion { version: mc_version }, sgdb.clone()]).collect();
    cover.extend_from_slice(&fallback);
    hero.extend(fallback);
    ArtHints { cover, hero, logo: vec![sgdb] }
}

pub(crate) fn version_art_in(data_dir: &Path, mc_version: Option<&str>) -> Option<PathBuf> {
    let caches = data_dir.join("metadata").join("caches");
    let text = std::fs::read_to_string(caches.join("version-arts.json")).ok()?;
    let map: HashMap<String, String> = serde_json::from_str(&text).ok()?;
    let path = map.get(pick_key(&map, mc_version)?)?;
    let hash = hex(&Sha1::digest(format!("{IMAGE_BASE}{path}").as_bytes()));
    Some(caches.join("images").join(format!("{hash}.source"))).filter(|p| p.is_file())
}

/// Exact version, else the longest key it extends (`1.21.1` → `1.21`), else the
/// newest key at or below it. `default` (a dirt texture) is never used.
fn pick_key<'a>(map: &'a HashMap<String, String>, version: Option<&str>) -> Option<&'a str> {
    let keys = || map.keys().filter_map(|k| parse(k).map(|p| (p, k.as_str())));
    let Some(want) = version.map(str::trim).filter(|v| !v.is_empty()) else {
        return keys().max_by(|a, b| a.0.cmp(&b.0)).map(|(_, k)| k);
    };
    if let Some((k, _)) = map.get_key_value(want).filter(|(k, _)| k.as_str() != "default") {
        return Some(k);
    }
    if let Some((_, k)) = keys().filter(|(_, k)| want.starts_with(&format!("{k}."))).max_by_key(|(_, k)| k.len()) {
        return Some(k);
    }
    let target = parse(want)?;
    keys().filter(|(p, _)| *p <= target).max_by(|a, b| a.0.cmp(&b.0)).map(|(_, k)| k)
}

fn parse(v: &str) -> Option<Vec<u32>> {
    v.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u32>>>().filter(|p| !p.is_empty())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> HashMap<String, String> {
        [("1.8", "a"), ("1.21", "b"), ("1.21.11", "c"), ("26.3", "d"), ("26.4", "e"), ("default", "x")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn picks_like_oneclient() {
        let m = map();
        assert_eq!(pick_key(&m, Some("26.3")), Some("26.3"));
        assert_eq!(pick_key(&m, Some("1.8.9")), Some("1.8"), "extends the major line");
        assert_eq!(pick_key(&m, Some("1.21.1")), Some("1.21"));
        assert_eq!(pick_key(&m, Some("1.21.11")), Some("1.21.11"));
        assert_eq!(pick_key(&m, Some("26.3.1")), Some("26.3"));
        assert_eq!(pick_key(&m, Some("1.20.4")), Some("1.8"), "nearest older");
        assert_eq!(pick_key(&m, None), Some("26.4"), "newest");
        assert_eq!(pick_key(&m, Some("1.7.10")), None);
        assert_eq!(pick_key(&m, Some("default")), None);
    }

    #[test]
    fn resolves_the_cached_file_by_url_hash() {
        let root = std::env::temp_dir().join(format!("ugl-oc-art-{}", std::process::id()));
        let caches = root.join("metadata/caches");
        std::fs::create_dir_all(caches.join("images")).unwrap();
        std::fs::write(caches.join("version-arts.json"), r#"{"26.3":"/oneclient/versions/art/Wilderness_Bound.webp"}"#)
            .unwrap();
        // sha1("https://data-v2.polyfrost.org/oneclient/versions/art/Wilderness_Bound.webp")
        let file = caches.join("images/1cc54bac8dc9387acee66929e1a6e7aa2b6b4edd.source");
        std::fs::write(&file, b"img").unwrap();
        let found = version_art_in(&root, Some("26.3"));
        let missing = version_art_in(&root, Some("1.8.9"));
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(found, Some(file));
        assert_eq!(missing, None);
    }
}
