//! Owned games from GOG Galaxy's local database
//! (`%ProgramData%\GOG.com\Galaxy\storage\galaxy-2.0.db`), opened **read-only**.
//!
//! Galaxy keeps every owned release in `ProductPurchaseDates`, keyed
//! `<platform>_<id>`; GOG's own are `gog_<productId>` (the rest belong to
//! platforms the user connected to Galaxy and have their own connectors here).
//! Titles, images and DLC lists are JSON values in `GamePieces`. Galaxy's
//! sign-in data is elsewhere and never read.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, LaunchSpec};

pub(crate) fn default_db() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join(r"GOG.com\Galaxy\storage\galaxy-2.0.db"))
}

#[derive(Default)]
struct Pieces {
    title: Option<String>,
    images: Option<Value>,
}

pub(crate) fn read_owned(path: &Path) -> Result<Vec<DiscoveredGame>, String> {
    let conn = ugl_core::util::open_sqlite_read_only(path)?;
    let err = |e: rusqlite::Error| e.to_string();

    let mut pieces: HashMap<String, Pieces> = HashMap::new();
    let mut dlcs: HashSet<String> = HashSet::new();
    let mut stmt = conn
        .prepare(
            "SELECT p.releaseKey, t.type, p.value FROM GamePieces p
             JOIN GamePieceTypes t ON t.id = p.gamePieceTypeId
             WHERE p.releaseKey LIKE 'gog\\_%' ESCAPE '\\'
               AND t.type IN ('title', 'originalTitle', 'originalImages', 'dlcs')",
        )
        .map_err(err)?;
    let mut rows = stmt.query([]).map_err(err)?;
    while let Some(r) = rows.next().map_err(err)? {
        let (key, kind): (String, String) = (r.get(0).map_err(err)?, r.get(1).map_err(err)?);
        let Some(value) = r.get::<_, Option<String>>(2).map_err(err)?.and_then(|v| serde_json::from_str(&v).ok())
        else {
            continue;
        };
        let value: Value = value;
        let title = || value["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        match kind.as_str() {
            // The title the user sees (they can rename games in Galaxy) wins.
            "title" => {
                if let Some(t) = title() {
                    pieces.entry(key).or_default().title = Some(t);
                }
            }
            "originalTitle" => {
                let entry = pieces.entry(key).or_default();
                entry.title = entry.title.take().or_else(title);
            }
            "originalImages" => pieces.entry(key).or_default().images = Some(value),
            _ => dlcs.extend(value["dlcs"].as_array().into_iter().flatten().filter_map(Value::as_str).map(Into::into)),
        }
    }

    let minutes = numbers(&conn, "SELECT releaseKey, minutesInGame FROM GameTimes");
    let mut stmt = conn.prepare("SELECT DISTINCT gameReleaseKey FROM ProductPurchaseDates").map_err(err)?;
    let keys = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
    let mut games = Vec::new();
    for key in keys {
        let key = key.map_err(err)?;
        let Some(id) = key.strip_prefix("gog_").filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        // No title = not a game in the library (packs, goodies).
        let Some(Pieces { title: Some(title), images }) = pieces.remove(&key) else { continue };
        if dlcs.contains(&key) {
            continue;
        }
        let open = LaunchSpec::Uri { uri: format!("goggalaxy://openGameView/{id}") };
        let mut game = DiscoveredGame::new(id, title, open.clone());
        game.install = Some(open);
        game.playtime_secs = minutes.get(&key).map(|m| m * 60).filter(|s| *s > 0);
        if let Some(images) = images {
            let art = |name: &str| {
                images[name]
                    .as_str()
                    .filter(|u| u.starts_with("https://"))
                    .map(|url| ArtRef::Url { url: url.to_string() })
                    .into_iter()
                    .collect()
            };
            game.art = ArtHints { cover: art("verticalCover"), hero: art("background"), logo: Vec::new() };
        }
        games.push(game);
    }
    games.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(games)
}

/// Optional extras: a missing table just means no numbers.
fn numbers(conn: &rusqlite::Connection, sql: &str) -> HashMap<String, i64> {
    let Ok(mut stmt) = conn.prepare(sql) else { return HashMap::new() };
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_owned_gog_games_only() {
        let db = std::env::temp_dir().join(format!("ugl-galaxy-test-{}.db", std::process::id()));
        std::fs::remove_file(&db).ok();
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch(
                r#"CREATE TABLE ProductPurchaseDates (gameReleaseKey TEXT, purchaseDate TEXT);
                CREATE TABLE GamePieceTypes (id INTEGER, type TEXT);
                CREATE TABLE GamePieces (releaseKey TEXT, gamePieceTypeId INTEGER, value TEXT);
                CREATE TABLE GameTimes (releaseKey TEXT, minutesInGame INTEGER);
                INSERT INTO ProductPurchaseDates VALUES ('gog_1', NULL), ('gog_2', NULL), ('gog_3', NULL), ('steam_9', NULL);
                INSERT INTO GamePieceTypes VALUES (1, 'title'), (2, 'originalTitle'), (3, 'originalImages'), (4, 'dlcs');
                INSERT INTO GamePieces VALUES
                  ('gog_1', 1, '{"title":"The Witcher 3"}'), ('gog_1', 2, '{"title":"Original"}'),
                  ('gog_1', 3, '{"background":"https://i.gog/b.webp","verticalCover":"https://i.gog/v.webp"}'),
                  ('gog_1', 4, '{"dlcs":["gog_2"]}'),
                  ('gog_2', 2, '{"title":"Blood and Wine"}'), ('steam_9', 1, '{"title":"Portal"}');
                INSERT INTO GameTimes VALUES ('gog_1', 90);"#,
            )
            .unwrap();
        let games = read_owned(&db);
        std::fs::remove_file(&db).ok();
        let games = games.unwrap();
        assert_eq!(games.len(), 1, "DLC, untitled and other platforms' entries are skipped");
        let g = &games[0];
        assert_eq!((g.platform_game_id.as_str(), g.title.as_str()), ("1", "The Witcher 3"));
        assert_eq!(g.playtime_secs, Some(5400));
        assert_eq!(g.install, Some(LaunchSpec::Uri { uri: "goggalaxy://openGameView/1".into() }));
        assert_eq!(g.art.cover, [ArtRef::Url { url: "https://i.gog/v.webp".into() }]);
    }
}
