//! The Ludusavi manifest: save locations for ~20k games, generated from
//! PCGamingWiki. It is a 17 MB YAML file, so it is downloaded at most weekly
//! (with an ETag) and indexed into a small SQLite database; lookups never
//! touch the YAML.

use rusqlite::{Connection, OptionalExtension, params};
use serde::de::{Deserializer as _, Error as _, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use ugl_core::{Error, Result};

pub const MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/mtkennerly/ludusavi-manifest/master/data/manifest.yaml";
const REFRESH_SECS: i64 = 7 * 24 * 3600;
const MAX_BYTES: usize = 96 * 1024 * 1024;
const SCHEMA: i64 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct When {
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub store: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileRule {
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub when: Vec<When>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestGame {
    pub name: String,
    pub files: BTreeMap<String, FileRule>,
    #[serde(default)]
    pub install_dirs: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    /// Chosen by the user.
    Manual,
    SteamId,
    Title,
    Alias,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ManifestStatus {
    /// Games with known save files.
    pub games: u64,
    /// Last successful check (unix seconds).
    pub checked_at: Option<i64>,
    /// Last time the content changed.
    pub updated_at: Option<i64>,
}

/// What we know about a game to find it in the manifest.
#[derive(Debug, Clone, Default)]
pub struct Lookup {
    pub name: Option<String>,
    pub steam_ids: Vec<u32>,
    pub titles: Vec<String>,
}

// ---- YAML shape (only the fields we use) ----

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawGame {
    #[serde(default)]
    files: BTreeMap<String, Option<FileRule>>,
    #[serde(default)]
    install_dir: BTreeMap<String, serde::de::IgnoredAny>,
    #[serde(default)]
    steam: Option<RawSteam>,
    #[serde(default)]
    id: Option<RawIds>,
    #[serde(default)]
    alias: Option<String>,
}

#[derive(Deserialize)]
struct RawSteam {
    #[serde(default)]
    id: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawIds {
    #[serde(default)]
    steam_extra: Vec<u32>,
}

struct EachGame<F>(F);

impl<'de, F> Visitor<'de> for EachGame<F>
where
    F: FnMut(String, RawGame) -> std::result::Result<(), String>,
{
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a map of game names to entries")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> std::result::Result<(), A::Error> {
        while let Some(name) = map.next_key::<String>()? {
            let game = map.next_value::<RawGame>()?;
            (self.0)(name, game).map_err(A::Error::custom)?;
        }
        Ok(())
    }
}

/// Lowercase letters and digits only, so "Baldur's Gate™ 3" == "baldurs gate 3".
pub fn normalize_title(title: &str) -> String {
    title.replace('&', "and").chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

pub struct ManifestIndex {
    path: PathBuf,
    conn: Mutex<Option<Connection>>,
}

impl ManifestIndex {
    /// Open the index in `cache_dir` (empty until the first refresh).
    pub fn open(cache_dir: &Path) -> Self {
        let path = cache_dir.join("ludusavi-manifest.sqlite3");
        let conn = Self::connect(&path);
        Self { path, conn: Mutex::new(conn) }
    }

    fn connect(path: &Path) -> Option<Connection> {
        if !path.exists() {
            return None;
        }
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        let schema = Self::meta(&conn, "schema")?;
        (schema == SCHEMA.to_string()).then_some(conn)
    }

    fn meta(conn: &Connection, key: &str) -> Option<String> {
        conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn status(&self) -> ManifestStatus {
        let guard = self.conn.lock().expect("manifest lock");
        let Some(conn) = guard.as_ref() else { return ManifestStatus::default() };
        ManifestStatus {
            games: conn.query_row("SELECT COUNT(*) FROM games", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as u64,
            checked_at: Self::meta(conn, "checked_at").and_then(|v| v.parse().ok()),
            updated_at: Self::meta(conn, "updated_at").and_then(|v| v.parse().ok()),
        }
    }

    /// True when the index is missing or older than a week.
    pub fn is_stale(&self, now: i64) -> bool {
        self.status().checked_at.is_none_or(|t| now - t > REFRESH_SECS)
    }

    /// Download the manifest if it changed (ETag) and rebuild the index.
    /// Returns whether the content changed.
    pub async fn refresh(&self, http: &reqwest::Client, now: i64) -> Result<bool> {
        let etag = self.conn.lock().expect("manifest lock").as_ref().and_then(|c| Self::meta(c, "etag"));
        let mut req = http.get(MANIFEST_URL).timeout(std::time::Duration::from_secs(300));
        if let Some(tag) = &etag {
            req = req.header(reqwest::header::IF_NONE_MATCH, tag);
        }
        let resp = req.send().await.map_err(|e| Error::Http(format!("save manifest: {e}")))?;
        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            self.touch(now)?;
            return Ok(false);
        }
        if !resp.status().is_success() {
            return Err(Error::Remote { service: "GitHub", detail: format!("save manifest: {}", resp.status()) });
        }
        let new_etag = resp.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()).map(str::to_string);
        if resp.content_length().is_some_and(|n| n as usize > MAX_BYTES) {
            return Err(Error::parse("save manifest", "unexpectedly large download"));
        }
        let bytes = resp.bytes().await.map_err(|e| Error::Http(format!("save manifest: {e}")))?;
        if bytes.len() > MAX_BYTES {
            return Err(Error::parse("save manifest", "unexpectedly large download"));
        }
        let started = std::time::Instant::now();
        let tmp = self.path.with_extension("sqlite3.tmp");
        let tmp2 = tmp.clone();
        let games = tokio::task::spawn_blocking(move || build_index(&tmp2, &bytes, new_etag.as_deref(), now))
            .await
            .map_err(crate::task_err)??;
        // Swap the new index in (the old connection must be closed first on Windows).
        let mut guard = self.conn.lock().expect("manifest lock");
        guard.take();
        let swapped = std::fs::rename(&tmp, &self.path).map_err(|e| Error::io(&self.path, e));
        *guard = Self::connect(&self.path);
        swapped?;
        tracing::info!(games, ms = started.elapsed().as_millis() as u64, "save manifest indexed");
        Ok(true)
    }

    /// Index a manifest file already on disk (tests, offline import).
    pub fn import(&self, yaml: &[u8], now: i64) -> Result<u64> {
        let tmp = self.path.with_extension("sqlite3.tmp");
        let games = build_index(&tmp, yaml, None, now)?;
        let mut guard = self.conn.lock().expect("manifest lock");
        guard.take();
        std::fs::rename(&tmp, &self.path).map_err(|e| Error::io(&self.path, e))?;
        *guard = Self::connect(&self.path);
        Ok(games)
    }

    fn touch(&self, now: i64) -> Result<()> {
        // The read-only connection can't write; use a short-lived one.
        let conn = Connection::open(&self.path)?;
        conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('checked_at', ?1)", [now.to_string()])?;
        Ok(())
    }

    /// Find a game: the user's choice, then Steam app id, then title or alias.
    pub fn lookup(&self, q: &Lookup) -> Result<Option<(ManifestGame, MatchKind)>> {
        let guard = self.conn.lock().expect("manifest lock");
        let Some(conn) = guard.as_ref() else { return Ok(None) };
        let by_name = |name: &str| -> Result<Option<ManifestGame>> {
            let data: Option<String> =
                conn.query_row("SELECT data FROM games WHERE name = ?1", [name], |r| r.get(0)).optional()?;
            Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
        };
        if let Some(name) = &q.name {
            return Ok(by_name(name)?.map(|g| (g, MatchKind::Manual)));
        }
        for id in &q.steam_ids {
            let name: Option<String> = conn
                .query_row("SELECT name FROM ids WHERE store = 'steam' AND id = ?1", [id.to_string()], |r| r.get(0))
                .optional()?;
            if let Some(g) = name.map(|n| by_name(&n)).transpose()?.flatten() {
                return Ok(Some((g, MatchKind::SteamId)));
            }
        }
        for title in &q.titles {
            let norm = normalize_title(title);
            if norm.is_empty() {
                continue;
            }
            let direct: Option<String> =
                conn.query_row("SELECT name FROM games WHERE norm = ?1 LIMIT 1", [&norm], |r| r.get(0)).optional()?;
            if let Some(g) = direct.map(|n| by_name(&n)).transpose()?.flatten() {
                return Ok(Some((g, MatchKind::Title)));
            }
            let alias: Option<String> =
                conn.query_row("SELECT name FROM aliases WHERE norm = ?1 LIMIT 1", [&norm], |r| r.get(0)).optional()?;
            if let Some(g) = alias.map(|n| by_name(&n)).transpose()?.flatten() {
                return Ok(Some((g, MatchKind::Alias)));
            }
        }
        Ok(None)
    }

    /// Manifest names containing `query`, for picking an entry by hand.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<String>> {
        let guard = self.conn.lock().expect("manifest lock");
        let Some(conn) = guard.as_ref() else { return Ok(Vec::new()) };
        let norm = normalize_title(query);
        if norm.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = conn.prepare(
            "SELECT name FROM games WHERE norm LIKE '%' || ?1 || '%' ESCAPE '\\'
             ORDER BY (norm = ?1) DESC, length(norm), name LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![norm, limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

fn build_index(path: &Path, yaml: &[u8], etag: Option<&str>, now: i64) -> Result<u64> {
    let _ = std::fs::remove_file(path);
    let mut conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;
         CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE games (name TEXT PRIMARY KEY, norm TEXT NOT NULL, data TEXT NOT NULL);
         CREATE TABLE ids (store TEXT NOT NULL, id TEXT NOT NULL, name TEXT NOT NULL, PRIMARY KEY (store, id));
         CREATE TABLE aliases (norm TEXT NOT NULL, name TEXT NOT NULL);",
    )?;
    let tx = conn.transaction()?;
    let mut games = 0u64;
    {
        let mut ins_game = tx.prepare("INSERT OR IGNORE INTO games (name, norm, data) VALUES (?1, ?2, ?3)")?;
        let mut ins_id = tx.prepare("INSERT OR IGNORE INTO ids (store, id, name) VALUES ('steam', ?1, ?2)")?;
        let mut ins_alias = tx.prepare("INSERT INTO aliases (norm, name) VALUES (?1, ?2)")?;
        let mut sink = |name: String, raw: RawGame| -> std::result::Result<(), String> {
            let db = |e: rusqlite::Error| e.to_string();
            if let Some(target) = raw.alias {
                ins_alias.execute(params![normalize_title(&name), target]).map_err(db)?;
                return Ok(());
            }
            let files: BTreeMap<String, FileRule> =
                raw.files.into_iter().map(|(k, v)| (k, v.unwrap_or_default())).collect();
            if files.is_empty() {
                return Ok(());
            }
            let game = ManifestGame { name: name.clone(), files, install_dirs: raw.install_dir.into_keys().collect() };
            let data = serde_json::to_string(&game).map_err(|e| e.to_string())?;
            ins_game.execute(params![name, normalize_title(&name), data]).map_err(db)?;
            let ids = raw.steam.and_then(|s| s.id).into_iter().chain(raw.id.into_iter().flat_map(|i| i.steam_extra));
            for id in ids {
                ins_id.execute(params![id.to_string(), name]).map_err(db)?;
            }
            games += 1;
            Ok(())
        };
        serde_yaml_ng::Deserializer::from_slice(yaml)
            .deserialize_map(EachGame(&mut sink))
            .map_err(|e| Error::parse("save manifest", e))?;
    }
    tx.execute_batch(
        "CREATE INDEX games_norm ON games(norm);
         CREATE INDEX aliases_norm ON aliases(norm);",
    )?;
    for (k, v) in [
        ("schema", Some(SCHEMA.to_string())),
        ("etag", etag.map(str::to_string)),
        ("checked_at", Some(now.to_string())),
        ("updated_at", Some(now.to_string())),
    ] {
        if let Some(v) = v {
            tx.execute("INSERT INTO meta (key, value) VALUES (?1, ?2)", params![k, v])?;
        }
    }
    tx.commit()?;
    drop(conn);
    Ok(games)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
"!Anyway!":
  cloud:
    steam: true
  files:
    "<winLocalAppData>/anyway":
      tags:
        - save
      when:
        - os: windows
  id:
    steamExtra:
      - 867990
  installDir:
    Anyway: {}
  steam:
    id: 866510
"KLAUS: Director's Cut":
  alias: Klaus
Klaus:
  files:
    "<base>/Saves": {}
  steam:
    id: 1
NoSaves:
  steam:
    id: 2
  registry:
    HKEY_CURRENT_USER/Software/X:
      tags:
        - save
"Baldur's Gate 3":
  files:
    "<winLocalAppData>/Larian Studios/Baldur's Gate 3/PlayerProfiles":
      tags: [save]
      when:
        - os: windows
          bit: 64
"#;

    #[test]
    fn indexes_and_looks_up() {
        let dir = std::env::temp_dir().join(format!("ugl-manifest-{}", crate::hex(&crate::random_bytes::<4>())));
        std::fs::create_dir_all(&dir).unwrap();
        let index = ManifestIndex::open(&dir);
        assert_eq!(index.status().games, 0);
        assert!(index.lookup(&Lookup { steam_ids: vec![866510], ..Default::default() }).unwrap().is_none());

        assert_eq!(index.import(SAMPLE.as_bytes(), 100).unwrap(), 3);
        let status = index.status();
        assert_eq!((status.games, status.checked_at), (3, Some(100)));
        assert!(index.is_stale(100 + REFRESH_SECS + 1) && !index.is_stale(101));

        let (g, how) = index.lookup(&Lookup { steam_ids: vec![867990], ..Default::default() }).unwrap().unwrap();
        assert_eq!((g.name.as_str(), how), ("!Anyway!", MatchKind::SteamId));
        assert_eq!(g.install_dirs, vec!["Anyway".to_string()]);
        assert_eq!(g.files["<winLocalAppData>/anyway"].when[0].os.as_deref(), Some("windows"));

        let (g, how) =
            index.lookup(&Lookup { titles: vec!["Baldur’s Gate™ 3".into()], ..Default::default() }).unwrap().unwrap();
        assert_eq!((g.name.as_str(), how), ("Baldur's Gate 3", MatchKind::Title));

        let (g, how) = index
            .lookup(&Lookup { titles: vec!["Klaus - Directors Cut".into()], ..Default::default() })
            .unwrap()
            .unwrap();
        assert_eq!((g.name.as_str(), how), ("Klaus", MatchKind::Alias));

        // entries without save files are not indexed
        assert!(index.lookup(&Lookup { steam_ids: vec![2], ..Default::default() }).unwrap().is_none());
        assert_eq!(index.search("baldur", 5).unwrap(), vec!["Baldur's Gate 3".to_string()]);

        // re-import while open (the swap must work on Windows)
        assert_eq!(index.import(SAMPLE.as_bytes(), 200).unwrap(), 3);
        assert_eq!(index.status().checked_at, Some(200));
        drop(index);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Parses the real manifest if one was downloaded to `UGL_MANIFEST`.
    #[test]
    #[ignore = "needs UGL_MANIFEST=<path to manifest.yaml>"]
    fn indexes_real_manifest() {
        let path = std::env::var("UGL_MANIFEST").expect("UGL_MANIFEST");
        let yaml = std::fs::read(path).unwrap();
        let dir = std::env::temp_dir().join("ugl-manifest-real");
        std::fs::create_dir_all(&dir).unwrap();
        let index = ManifestIndex::open(&dir);
        let t = std::time::Instant::now();
        let n = index.import(&yaml, 0).unwrap();
        eprintln!("indexed {n} games in {:?}", t.elapsed());
        assert!(n > 15_000);
        let (celeste, _) = index.lookup(&Lookup { steam_ids: vec![504230], ..Default::default() }).unwrap().unwrap();
        assert_eq!(celeste.name, "Celeste");
    }
}
