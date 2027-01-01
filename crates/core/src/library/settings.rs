use super::Library;
use crate::{Error, Result};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Preference keys the backend itself reads. The UI may store other keys
/// (e.g. per-view layouts under `layout:*`).
pub mod keys {
    pub const CLOSE_TO_TRAY: &str = "close_to_tray";
    pub const MINIMIZE_ON_LAUNCH: &str = "minimize_on_launch";
    pub const ACTIVE_THEME: &str = "active_theme";

    // Playtime tracker
    pub const TRACKER_ENABLED: &str = "tracker:enabled";
    /// Minutes without input before play time counts as idle; 0 disables AFK detection.
    pub const TRACKER_IDLE_MINUTES: &str = "tracker:idle_minutes";

    // Discord Rich Presence
    pub const DISCORD_ENABLED: &str = "discord:enabled";
    pub const DISCORD_CLIENT_ID: &str = "discord:client_id";
    pub const DISCORD_SHOW_TITLE: &str = "discord:show_title";
    pub const DISCORD_SHOW_PLATFORM: &str = "discord:show_platform";
    pub const DISCORD_SHOW_ELAPSED: &str = "discord:show_elapsed";
    /// Temporarily broadcast nothing (quick toggle in the tray).
    pub const DISCORD_STEALTH: &str = "discord:stealth";

    // Save backup
    /// Back up after playing and sync before launching (per-game opt-out too).
    pub const SAVES_AUTO: &str = "saves:auto";
    /// Snapshots kept per game in each location.
    pub const SAVES_KEEP: &str = "saves:keep";

    /// Keep the library current automatically (install-folder watching,
    /// periodic and on-focus account sync).
    pub const LIBRARY_AUTO_SYNC: &str = "library:auto_sync";

    /// Start games without their store's launcher when they allow it.
    pub const LAUNCH_DIRECT: &str = "launch:direct";

    // Store page
    /// Include Epic's free-games feed (undocumented endpoint, so opt-in).
    pub const STORE_EPIC_FREE: &str = "store:epic_free";
    /// Desktop notification when a game becomes free to keep.
    pub const STORE_NOTIFY: &str = "store:notify_free";
    pub const STORE_NOTIFY_WISHLIST: &str = "store:notify_wishlist";
    /// Check the stores in the background (every few hours).
    pub const STORE_AUTO_REFRESH: &str = "store:auto_refresh";
    /// Store region for prices ("PH", "US"…); empty = the OS region.
    pub const STORE_COUNTRY: &str = "store:country";
    /// Free games already announced (internal; "steam:123", "epic:<id>").
    pub const STORE_SEEN_FREE: &str = "store:seen_free";

    /// Opt-in flag for a platform's unofficial (Tier 2) integration.
    pub fn unofficial_enabled(platform: crate::PlatformId) -> String {
        format!("unofficial_enabled:{}", platform.as_str())
    }
}

/// The `LAUNCH_DIRECT` setting, for code already holding the connection.
pub(crate) fn direct_by_default(conn: &rusqlite::Connection) -> Result<bool> {
    let raw: Option<String> =
        conn.query_row("SELECT value FROM settings WHERE key = ?1", [keys::LAUNCH_DIRECT], |r| r.get(0)).optional()?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or(true))
}

impl Library {
    pub async fn setting_raw(&self, key: String) -> Result<Option<serde_json::Value>> {
        self.with_db(move |conn| {
            let raw: Option<String> =
                conn.query_row("SELECT value FROM settings WHERE key = ?1", [&key], |r| r.get(0)).optional()?;
            Ok(raw.map(|r| serde_json::from_str(&r)).transpose()?)
        })
        .await
    }

    pub async fn setting<T: DeserializeOwned + Send + 'static>(&self, key: &str, default: T) -> T {
        match self.setting_raw(key.to_string()).await {
            Ok(Some(v)) => serde_json::from_value(v).unwrap_or(default),
            _ => default,
        }
    }

    pub async fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let key = key.to_string();
        if key.is_empty() || key.len() > 128 {
            return Err(Error::parse("setting key", "must be 1–128 characters"));
        }
        let json = serde_json::to_string(value)?;
        if json.len() > 64 * 1024 {
            return Err(Error::parse("setting value", "too large"));
        }
        self.with_db(move |conn| {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, json],
            )?;
            Ok(())
        })
        .await
    }

    /// All settings, for the UI to hydrate from in one call.
    pub async fn all_settings(&self) -> Result<serde_json::Map<String, serde_json::Value>> {
        self.with_db(|conn| {
            let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
            let mut out = serde_json::Map::new();
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let key: String = r.get(0)?;
                let value: String = r.get(1)?;
                if let Ok(v) = serde_json::from_str(&value) {
                    out.insert(key, v);
                }
            }
            Ok(out)
        })
        .await
    }
}
