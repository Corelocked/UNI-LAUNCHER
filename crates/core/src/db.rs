use crate::{Error, Result};
use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};
use std::path::Path;

/// Schema history. Append new migrations; never edit shipped ones.
const MIGRATIONS: &[&str] = &[
    // 1: library core
    r#"
    CREATE TABLE games (
        id          INTEGER PRIMARY KEY,
        title       TEXT    NOT NULL,
        sort_title  TEXT    NOT NULL,
        -- normalized title used for cross-platform grouping; NULL = never auto-group
        dedup_key   TEXT,
        favorite    INTEGER NOT NULL DEFAULT 0,
        hidden      INTEGER NOT NULL DEFAULT 0,
        created_at  INTEGER NOT NULL
    );
    CREATE INDEX games_dedup_key ON games(dedup_key) WHERE dedup_key IS NOT NULL;

    CREATE TABLE game_sources (
        id               INTEGER PRIMARY KEY,
        game_id          INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
        platform         TEXT    NOT NULL,
        platform_game_id TEXT    NOT NULL,
        title            TEXT    NOT NULL,
        subtitle         TEXT,
        installed        INTEGER NOT NULL,
        install_dir      TEXT,
        launch_json      TEXT    NOT NULL,
        uninstall_json   TEXT,
        -- reported by the platform's local data (unix seconds / seconds)
        last_played      INTEGER,
        playtime_secs    INTEGER,
        -- set when launched from this app
        launched_at      INTEGER,
        -- user overrides
        extra_args_json  TEXT,
        exe_override     TEXT,
        last_seen        INTEGER NOT NULL,
        UNIQUE (platform, platform_game_id)
    );
    CREATE INDEX game_sources_game ON game_sources(game_id);

    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "#,
    // 2: accounts & owned games, collections, artwork cache
    r#"
    ALTER TABLE game_sources ADD COLUMN owned INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE game_sources ADD COLUMN install_json TEXT;

    CREATE TABLE accounts (
        id           INTEGER PRIMARY KEY,
        platform     TEXT    NOT NULL,
        account_id   TEXT    NOT NULL,
        display_name TEXT,
        -- key into the OS keychain; the secret itself is never stored here
        secret_ref   TEXT    NOT NULL,
        linked_at    INTEGER NOT NULL,
        last_sync    INTEGER,
        last_error   TEXT,
        UNIQUE (platform, account_id)
    );

    CREATE TABLE collections (
        id         INTEGER PRIMARY KEY,
        name       TEXT    NOT NULL UNIQUE COLLATE NOCASE,
        created_at INTEGER NOT NULL
    );
    CREATE TABLE collection_games (
        collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
        game_id       INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
        PRIMARY KEY (collection_id, game_id)
    );

    CREATE TABLE artwork (
        source_id    INTEGER NOT NULL REFERENCES game_sources(id) ON DELETE CASCADE,
        kind         TEXT    NOT NULL,
        -- candidate origins (JSON array of ArtRef), tried in order
        origins_json TEXT    NOT NULL,
        -- cached, resized WebP on disk
        path         TEXT,
        status       TEXT    NOT NULL DEFAULT 'pending', -- pending | ok | missing | error
        attempts     INTEGER NOT NULL DEFAULT 0,
        updated_at   INTEGER NOT NULL,
        PRIMARY KEY (source_id, kind)
    );
    CREATE INDEX artwork_status ON artwork(status);
    "#,
    // 3: playtime tracking, presence privacy
    r#"
    -- how the tracker recognizes the game running (JSON ProcessHints; NULL = use install_dir)
    ALTER TABLE game_sources ADD COLUMN process_json TEXT;
    -- when the platform-reported playtime_secs last changed. Local sessions that
    -- ended before this are already included in the platform's total.
    ALTER TABLE game_sources ADD COLUMN playtime_reported_at INTEGER;
    UPDATE game_sources SET playtime_reported_at = last_seen WHERE playtime_secs IS NOT NULL;

    -- never broadcast this game to Discord
    ALTER TABLE games ADD COLUMN presence_hidden INTEGER NOT NULL DEFAULT 0;

    -- the https URL an artwork image was downloaded from (for Discord presence)
    ALTER TABLE artwork ADD COLUMN remote_url TEXT;

    CREATE TABLE sessions (
        id          INTEGER PRIMARY KEY,
        source_id   INTEGER NOT NULL REFERENCES game_sources(id) ON DELETE CASCADE,
        started_at  INTEGER NOT NULL,
        -- last heartbeat while open; exit time once closed
        ended_at    INTEGER NOT NULL,
        active_secs INTEGER NOT NULL DEFAULT 0,
        idle_secs   INTEGER NOT NULL DEFAULT 0,
        open        INTEGER NOT NULL DEFAULT 1,
        UNIQUE (source_id, started_at)
    );
    CREATE INDEX sessions_source_end ON sessions(source_id, ended_at);
    CREATE INDEX sessions_start ON sessions(started_at);
    "#,
    // 4: save-game backup
    r#"
    CREATE TABLE save_backends (
        id          INTEGER PRIMARY KEY,
        name        TEXT    NOT NULL,
        -- BackendConfig JSON (no secrets)
        config_json TEXT    NOT NULL,
        -- keychain keys for the password / secret access key and the derived
        -- encryption key; the secrets themselves are never stored here
        secret_ref  TEXT,
        key_ref     TEXT,
        encrypted   INTEGER NOT NULL DEFAULT 0,
        enabled     INTEGER NOT NULL DEFAULT 1,
        created_at  INTEGER NOT NULL,
        last_ok     INTEGER,
        last_error  TEXT
    );

    -- per-game preferences (no row = defaults)
    CREATE TABLE save_prefs (
        game_id           INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
        auto_sync         INTEGER NOT NULL DEFAULT 1,
        custom_paths_json TEXT,
        -- the user's choice of manifest entry when automatic matching fails
        manifest_name     TEXT
    );

    -- the save state this PC last had in common with the backups (after a
    -- backup or restore); the base for detecting sync conflicts
    CREATE TABLE save_state (
        game_id     INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
        snapshot_id TEXT    NOT NULL,
        tree_hash   TEXT    NOT NULL,
        synced_at   INTEGER NOT NULL
    );
    "#,
    // 5: heroes are now kept at full-window size with a tile thumbnail; refetch them once
    r#"
    UPDATE artwork SET status = 'pending', attempts = 0 WHERE kind = 'hero' AND status = 'ok';
    "#,
    // 6: artwork the user picked for a game; overrides every source's fetched art
    r#"
    CREATE TABLE custom_art (
        game_id    INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
        kind       TEXT    NOT NULL, -- cover | hero | logo
        -- processed WebP in the data dir (not the cache: it can't be refetched)
        path       TEXT    NOT NULL,
        -- size of the image the user picked, before downscaling
        width      INTEGER NOT NULL,
        height     INTEGER NOT NULL,
        -- unix millis; doubles as the cache-busting version
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (game_id, kind)
    );
    "#,
    // 7: pending/running game updates reported by the launcher (JSON UpdateState)
    r#"
    ALTER TABLE game_sources ADD COLUMN update_json TEXT;
    "#,
    // 8: personal library, source preferences and local installation history.
    r#"
    ALTER TABLE games ADD COLUMN preferred_source INTEGER REFERENCES game_sources(id) ON DELETE SET NULL;
    ALTER TABLE games ADD COLUMN progress TEXT NOT NULL DEFAULT '';
    ALTER TABLE games ADD COLUMN finished_at INTEGER;
    ALTER TABLE games ADD COLUMN queue_position INTEGER;
    ALTER TABLE games ADD COLUMN local_coop INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE game_sources ADD COLUMN access TEXT;
    UPDATE game_sources SET platform_game_id = 'manual:' || lower(hex(randomblob(16))) WHERE platform='manual';
    ALTER TABLE game_sources ADD COLUMN installed_at INTEGER;
    CREATE TRIGGER first_install AFTER INSERT ON game_sources WHEN NEW.installed = 1
    BEGIN
        UPDATE game_sources SET installed_at = NEW.last_seen WHERE id = NEW.id;
    END;
    CREATE TRIGGER reinstall AFTER UPDATE OF installed ON game_sources WHEN OLD.installed = 0 AND NEW.installed = 1
    BEGIN
        UPDATE game_sources SET installed_at = NEW.last_seen WHERE id = NEW.id;
    END;
    "#,
    // 9: online update checks (JSON UpdateCheck from scans) and the newest
    // version the app's update worker found for them.
    r#"
    ALTER TABLE game_sources ADD COLUMN update_check_json TEXT;
    ALTER TABLE game_sources ADD COLUMN latest_version TEXT;
    "#,
    // 10: starting games without their store's launcher: the command (JSON
    // LaunchSpec), and the user's per-copy choice ('store' | 'direct'; NULL =
    // follow the setting).
    r#"
    ALTER TABLE game_sources ADD COLUMN direct_json TEXT;
    ALTER TABLE game_sources ADD COLUMN launch_via TEXT;
    "#,
];

pub fn migrations() -> Migrations<'static> {
    Migrations::new(MIGRATIONS.iter().map(|sql| M::up(sql)).collect())
}

pub fn open(path: &Path) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    configure(&mut conn)?;
    Ok(conn)
}

pub fn open_in_memory() -> Result<Connection> {
    let mut conn = Connection::open_in_memory()?;
    configure(&mut conn)?;
    Ok(conn)
}

fn configure(conn: &mut Connection) -> Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrations().to_latest(conn).map_err(Error::from)
}

#[cfg(test)]
mod tests {
    #[test]
    fn migrations_are_valid() {
        super::migrations().validate().unwrap();
    }
}
