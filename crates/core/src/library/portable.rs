//! Portable metadata only. Launch commands, machine paths, accounts and secrets
//! are deliberately local. A store scan supplies authoritative launch actions.
use super::Library;
use crate::util::{sort_title, unix_now};
use crate::{ArtKind, Error, LaunchSpec, PlatformId, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{BufReader, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
struct Archive {
    version: u32,
    games: Vec<Entry>,
    collections: Vec<String>,
    presets: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    title: String,
    group: Option<String>,
    favorite: bool,
    hidden: bool,
    private: bool,
    progress: String,
    finished: Option<i64>,
    position: Option<i64>,
    coop: bool,
    collections: Vec<String>,
    copies: Vec<CopyInfo>,
    art: Vec<Artwork>,
}

#[derive(Serialize, Deserialize)]
struct CopyInfo {
    platform: PlatformId,
    key: String,
    title: String,
    access: Option<String>,
    installed: bool,
    preferred: bool,
    last_played: Option<i64>,
    seconds: Option<i64>,
    reported_at: Option<i64>,
    sessions: Vec<[i64; 4]>,
}

#[derive(Serialize, Deserialize)]
struct Artwork {
    kind: ArtKind,
    width: u32,
    height: u32,
    encoded: String,
    thumbnail: Option<String>,
}

fn snapshot(conn: &Connection) -> Result<Archive> {
    let collections =
        conn.prepare("SELECT name FROM collections")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let presets = conn.query_row("SELECT value FROM settings WHERE key='ui:presets'", [], |r| r.get(0)).optional()?;
    let mut games = Vec::new();
    let mut entries = conn.prepare(
        "SELECT id, title, dedup_key, favorite, hidden, presence_hidden, progress, finished_at,
                queue_position, local_coop, preferred_source FROM games",
    )?;
    let mut copies = conn.prepare(
        "SELECT id, platform, platform_game_id, title, access, owned, last_played, launched_at, playtime_secs,
                playtime_reported_at, installed FROM game_sources WHERE game_id = ?1",
    )?;
    let mut sessions =
        conn.prepare("SELECT started_at,ended_at,active_secs,idle_secs FROM sessions WHERE source_id=?1 AND open=0")?;
    let mut members =
        conn.prepare("SELECT name FROM collections JOIN collection_games ON collection_id=id WHERE game_id=?1")?;
    let mut images = conn.prepare("SELECT kind,path,width,height FROM custom_art WHERE game_id=?1")?;
    let mut rows = entries.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let preferred: Option<i64> = row.get(10)?;
        let mut entry = Entry {
            title: row.get(1)?,
            group: row.get(2)?,
            favorite: row.get(3)?,
            hidden: row.get(4)?,
            private: row.get(5)?,
            progress: row.get(6)?,
            finished: row.get(7)?,
            position: row.get(8)?,
            coop: row.get(9)?,
            collections: members.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?,
            copies: vec![],
            art: vec![],
        };
        let mut sources = copies.query([id])?;
        while let Some(s) = sources.next()? {
            let source: i64 = s.get(0)?;
            let owned: bool = s.get(5)?;
            entry.copies.push(CopyInfo {
                platform: s.get::<_, String>(1)?.parse()?,
                key: s.get(2)?,
                title: s.get(3)?,
                access: s.get::<_, Option<String>>(4)?.or_else(|| owned.then(|| "owned".into())),
                installed: s.get(10)?,
                preferred: Some(source) == preferred,
                last_played: s.get::<_, Option<i64>>(6)?.max(s.get(7)?),
                seconds: s.get(8)?,
                reported_at: s.get(9)?,
                sessions: sessions
                    .query_map([source], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))?
                    .collect::<Result<_, _>>()?,
            });
        }
        let mut art = images.query([id])?;
        while let Some(a) = art.next()? {
            let path = PathBuf::from(a.get::<_, String>(1)?);
            let thumb = path.with_extension("thumb.webp");
            entry.art.push(Artwork {
                kind: ArtKind::parse(&a.get::<_, String>(0)?).ok_or_else(|| Error::parse("art", "invalid kind"))?,
                width: a.get(2)?,
                height: a.get(3)?,
                encoded: STANDARD.encode(fs::read(path)?),
                thumbnail: if thumb.is_file() { Some(STANDARD.encode(fs::read(thumb)?)) } else { None },
            });
        }
        games.push(entry);
    }
    Ok(Archive { version: 1, games, collections, presets })
}

fn write_art(path: &Path, encoded: &str) -> Result<()> {
    let bytes = STANDARD.decode(encoded).map_err(|e| Error::parse("backup artwork", e))?;
    if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
        return Err(Error::parse("backup artwork", "expected WebP"));
    }
    fs::write(path, bytes)?;
    Ok(())
}

fn restore(conn: &mut Connection, archive: Archive, dir: &Path) -> Result<usize> {
    if archive.version != 1 {
        return Err(Error::Unsupported("unknown library backup version".into()));
    }
    let tx = conn.transaction()?;
    let now = unix_now();
    let mut staged = Vec::new();
    let mut replaced = Vec::new();
    for name in archive.collections {
        tx.execute("INSERT OR IGNORE INTO collections(name,created_at) VALUES(?1,?2)", params![name, now])?;
    }
    if let Some(presets) = archive.presets {
        let _: Vec<serde_json::Value> = serde_json::from_str(&presets)?;
        tx.execute("INSERT OR REPLACE INTO settings(key,value) VALUES('ui:presets',?1)", [presets])?;
    }
    let count = archive.games.len();
    for game in archive.games {
        let mut matched = None;
        for copy in &game.copies {
            let existing: Option<i64> = tx
                .query_row(
                    "SELECT game_id FROM game_sources WHERE platform=?1 AND platform_game_id=?2",
                    params![copy.platform.as_str(), copy.key],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = existing {
                if matched.is_some_and(|old| old != id) {
                    return Err(Error::Unsupported(format!(
                        "Merge the existing copies of {} before restoring",
                        game.title
                    )));
                }
                matched = Some(id);
            }
        }
        let id = if let Some(id) = matched {
            id
        } else {
            tx.execute(
                "INSERT INTO games(title,sort_title,dedup_key,created_at) VALUES(?1,?2,?3,?4)",
                params![game.title, sort_title(&game.title), game.group, now],
            )?;
            tx.last_insert_rowid()
        };
        tx.execute(
            "UPDATE games SET favorite=?2, hidden=?3, presence_hidden=?4, progress=?5, finished_at=?6,
             queue_position=?7, local_coop=?8, preferred_source=NULL WHERE id=?1",
            params![
                id,
                game.favorite,
                game.hidden,
                game.private,
                game.progress,
                game.finished,
                game.position,
                game.coop
            ],
        )?;
        for name in game.collections {
            tx.execute(
                "INSERT OR IGNORE INTO collection_games SELECT id,?1 FROM collections WHERE name=?2",
                params![id, name],
            )?;
        }
        for copy in game.copies {
            let spec = serde_json::to_string(&LaunchSpec::Uri { uri: String::new() })?;
            let source: i64 = tx.query_row(
                "INSERT INTO game_sources(game_id, platform, platform_game_id, title, installed, launch_json,
                    last_seen, access, last_played, playtime_secs, playtime_reported_at)
                VALUES(?1,?2,?3,?4,0,?5,?6,COALESCE(?7,CASE WHEN ?11 THEN 'library' END),?8,?9,?10)
                ON CONFLICT(platform,platform_game_id) DO UPDATE SET
                access=COALESCE(?7,access),last_played=NULLIF(MAX(COALESCE(last_played,0),COALESCE(?8,0)),0),
                playtime_secs=COALESCE(playtime_secs,?9),playtime_reported_at=COALESCE(playtime_reported_at,?10)
                RETURNING id",
                params![
                    id,
                    copy.platform.as_str(),
                    copy.key,
                    copy.title,
                    spec,
                    now,
                    copy.access,
                    copy.last_played,
                    copy.seconds,
                    copy.reported_at,
                    copy.installed
                ],
                |r| r.get(0),
            )?;
            if copy.preferred {
                tx.execute("UPDATE games SET preferred_source=?2 WHERE id=?1", params![id, source])?;
            }
            for [start, end, active, idle] in copy.sessions {
                if start < 0
                    || end < start
                    || active < 0
                    || idle < 0
                    || end > 253402300799
                    || active > end - start + 300
                    || idle > end - start + 300
                {
                    return Err(Error::parse("backup", "invalid session"));
                }
                tx.execute("INSERT OR IGNORE INTO sessions(source_id,started_at,ended_at,active_secs,idle_secs,open) VALUES(?1,?2,?3,?4,?5,0)",
                    params![source,start,end,active,idle])?;
            }
        }
        for art in game.art {
            let old: Option<String> = tx
                .query_row(
                    "SELECT path FROM custom_art WHERE game_id=?1 AND kind=?2",
                    params![id, art.kind.as_str()],
                    |r| r.get(0),
                )
                .optional()?;
            let temporary =
                tempfile::Builder::new().prefix("restored-").suffix(".webp").tempfile_in(dir)?.into_temp_path();
            write_art(&temporary, &art.encoded)?;
            if let Some(thumb) = art.thumbnail {
                let path = temporary.with_extension("thumb.webp");
                let file = fs::File::create_new(&path)?;
                let thumb_file = tempfile::NamedTempFile::from_parts(file, tempfile::TempPath::try_from_path(path)?)
                    .into_temp_path();
                write_art(&thumb_file, &thumb)?;
                staged.push(thumb_file);
            }
            tx.execute("INSERT OR REPLACE INTO custom_art(game_id,kind,path,width,height,updated_at) VALUES(?1,?2,?3,?4,?5,?6)",
                params![id,art.kind.as_str(),temporary.to_string_lossy(),art.width,art.height,now*1000])?;
            staged.push(temporary);
            replaced.extend(old.map(PathBuf::from));
        }
    }
    tx.commit()?;
    for file in &mut staged {
        file.disable_cleanup(true);
    }
    for old in replaced.into_iter().filter(|p| p.parent() == Some(dir)) {
        let _ = fs::remove_file(old.with_extension("thumb.webp"));
        let _ = fs::remove_file(old);
    }
    Ok(count)
}

impl Library {
    pub async fn backup_library(&self, path: PathBuf) -> Result<usize> {
        let archive = self.with_db(|conn| snapshot(conn)).await?;
        tokio::task::spawn_blocking(move || {
            let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
            serde_json::to_writer(&mut file, &archive)?;
            file.flush()?;
            file.as_file().sync_all()?;
            file.persist(path).map_err(|e| e.error)?;
            Ok(archive.games.len())
        })
        .await
        .map_err(|e| Error::Task(e.to_string()))?
    }

    pub async fn restore_library(&self, path: PathBuf, dir: PathBuf) -> Result<usize> {
        self.with_db(move |conn| {
            let archive = serde_json::from_reader(BufReader::new(fs::File::open(path)?))?;
            restore(conn, archive, &dir)
        })
        .await
    }
}
