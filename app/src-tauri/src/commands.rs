//! Tauri IPC commands. Thin wrappers: domain logic lives in `ugl_core`.

use crate::saves::{
    BackendView, BackupReport, EVENT_SAVES_CONFLICT, GameSaves, NewBackend, RestoreReport, SaveChoice, SaveConflict,
    SavesOverview, SnapshotList,
};
use crate::theme::{Theme, ThemeSummary, WindowEffect};
use crate::{AppState, tray};
use base64::Engine;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use ugl_core::account::{AccountSyncReport, AccountView, LinkRequest};
use ugl_core::library::{
    CollectionView, GameView, PlatformInfo, PlatformScan, SavePrefs, SessionView, Stats, setting_keys,
};
use ugl_core::secrets::keys::STEAMGRIDDB_API_KEY;
use ugl_core::{ArtKind, Error, PlatformId};

type CmdResult<T> = Result<T, Error>;

pub const EVENT_ACCOUNTS_SYNCED: &str = "accounts://synced";
pub const EVENT_THEME_CHANGED: &str = "theme://changed";
pub const EVENT_THEMES_LISTED: &str = "theme://list-changed";
/// Settings changed outside the UI (e.g. the tray's stealth toggle).
pub const EVENT_SETTINGS_CHANGED: &str = "settings://changed";

// ---------- library ----------

#[tauri::command]
pub fn platforms(state: State<'_, AppState>) -> Vec<PlatformInfo> {
    state.library.platforms()
}

#[tauri::command]
pub async fn library_list(state: State<'_, AppState>) -> CmdResult<Vec<GameView>> {
    state.library.list().await
}

/// Local scan, then account sync, then artwork, emitting progress events.
/// Shares a lock with the automatic refreshes, so they never overlap.
pub async fn refresh_all(app: &AppHandle) -> CmdResult<Vec<PlatformScan>> {
    let sync = std::sync::Arc::clone(&app.state::<AppState>().sync);
    sync.refresh_all(app).await
}

#[tauri::command]
pub async fn library_scan(app: AppHandle) -> CmdResult<Vec<PlatformScan>> {
    refresh_all(&app).await
}

#[tauri::command]
pub async fn library_search(state: State<'_, AppState>, query: String) -> CmdResult<Vec<i64>> {
    state.library.search(query).await
}

#[tauri::command]
pub async fn game_edit(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    edit: ugl_core::library::GameEdit,
) -> CmdResult<()> {
    state.library.edit_game(id, edit).await?;
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub async fn library_backup(state: State<'_, AppState>, path: PathBuf) -> CmdResult<usize> {
    if !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("unilib")) {
        return Err(Error::parse("backup", "choose a .unilib file"));
    }
    state.library.backup_library(path).await
}

#[tauri::command]
pub async fn library_restore(app: AppHandle, state: State<'_, AppState>, path: PathBuf) -> CmdResult<usize> {
    let n = state.library.restore_library(path, state.custom_art_dir.clone()).await?;
    state.sync.scan_local(&app).await?;
    Ok(n)
}

#[tauri::command]
pub async fn import_titles(
    state: State<'_, AppState>,
    platform: PlatformId,
    titles: String,
    subscription: bool,
) -> CmdResult<usize> {
    state.library.import_titles(platform, titles, subscription).await
}

#[tauri::command]
pub async fn retry_account(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.sync.retry_account(&app, id).await
}

#[tauri::command]
pub async fn game_set_favorite(state: State<'_, AppState>, game_id: i64, value: bool) -> CmdResult<()> {
    state.library.set_favorite(game_id, value).await
}

fn art_kind(kind: &str) -> CmdResult<ArtKind> {
    ArtKind::parse(kind).ok_or_else(|| Error::parse("artwork kind", kind))
}

/// Delete an artwork file and its tile thumbnail, if present.
fn remove_art_file(path: &std::path::Path) {
    for p in [path.to_path_buf(), ugl_artwork::thumb_path(path)] {
        if let Err(e) = std::fs::remove_file(&p)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("could not delete {}: {e}", p.display());
        }
    }
}

/// Use an image file the user picked as a game's cover, hero or logo. It is
/// resized like fetched art and copied into the app's data folder, so the
/// original can be moved or deleted. Returns the original's size.
#[tauri::command]
pub async fn game_art_set(
    state: State<'_, AppState>,
    game_id: i64,
    kind: String,
    path: PathBuf,
) -> CmdResult<(u32, u32)> {
    let kind = art_kind(&kind)?;
    if !state.library.game_exists(game_id).await? {
        return Err(Error::NotFound(format!("game {game_id}")));
    }
    let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    // A new name per pick: the webview never shows a stale cached image.
    let out = state.custom_art_dir.join(format!("g{game_id}-{}-{millis}.webp", kind.as_str()));
    let target = out.clone();
    let size = tokio::task::spawn_blocking(move || {
        let meta = std::fs::metadata(&path).map_err(|e| Error::io(&path, e))?;
        if meta.len() > ugl_artwork::MAX_CUSTOM_BYTES as u64 {
            return Err(Error::parse("image", "file is larger than 40 MB"));
        }
        let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
        ugl_artwork::encode_custom(&bytes, kind, &target).map_err(|e| Error::parse("image", e))
    })
    .await
    .map_err(|e| Error::Task(e.to_string()))??;
    match state.library.custom_art_set(game_id, kind, out.clone(), size).await {
        Ok(old) => {
            if let Some(old) = old {
                remove_art_file(&old);
            }
            Ok(size)
        }
        Err(e) => {
            remove_art_file(&out);
            Err(e)
        }
    }
}

/// Download a remote https image URL (e.g. from the artwork browser or pasted URL)
/// and store it as custom artwork for this game slot.
#[tauri::command]
pub async fn game_art_set_url(
    state: State<'_, AppState>,
    game_id: i64,
    kind: String,
    url: String,
) -> CmdResult<(u32, u32)> {
    let kind = art_kind(&kind)?;
    if !state.library.game_exists(game_id).await? {
        return Err(Error::NotFound(format!("game {game_id}")));
    }
    let bytes = ugl_artwork::download_image(&state.http, url.trim()).await.map_err(|e| Error::parse("image", e))?;
    let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let out = state.custom_art_dir.join(format!("g{game_id}-{}-{millis}.webp", kind.as_str()));
    let target = out.clone();
    let size = tokio::task::spawn_blocking(move || {
        ugl_artwork::encode_custom(&bytes, kind, &target).map_err(|e| Error::parse("image", e))
    })
    .await
    .map_err(|e| Error::Task(e.to_string()))??;
    match state.library.custom_art_set(game_id, kind, out.clone(), size).await {
        Ok(old) => {
            if let Some(old) = old {
                remove_art_file(&old);
            }
            Ok(size)
        }
        Err(e) => {
            remove_art_file(&out);
            Err(e)
        }
    }
}

/// Search official Steam assets + SteamGridDB (when a key is set) for artwork candidates.
#[tauri::command]
pub async fn game_art_search(
    state: State<'_, AppState>,
    game_id: i64,
    kind: String,
    query: Option<String>,
) -> CmdResult<Vec<ugl_artwork::ArtCandidate>> {
    let kind = art_kind(&kind)?;
    let (title, steam_appid) = state.library.game_art_lookup(game_id).await?;
    let custom_q = query.as_deref().map(str::trim).filter(|q| !q.is_empty());
    let search_title = custom_q.unwrap_or(&title).to_string();
    // If the user typed a different search term, don't pin the lookup to the old Steam appid.
    let appid = if custom_q.is_some() { None } else { steam_appid };
    let secrets = state.library.secrets();
    let sgdb_key = tokio::task::spawn_blocking(move || secrets.get(STEAMGRIDDB_API_KEY))
        .await
        .map_err(|e| Error::Task(e.to_string()))?
        .unwrap_or(None);
    ugl_artwork::search_artwork(&state.http, sgdb_key.as_deref(), &search_title, appid, kind)
        .await
        .map_err(|e| Error::parse("artwork search", e))
}

/// Re-fetch automatic artwork for a single game (upgrades quality / tries new sources).
#[tauri::command]
pub async fn game_art_refresh(app: AppHandle, state: State<'_, AppState>, game_id: i64) -> CmdResult<usize> {
    let n = state.library.art_refresh_game(game_id).await?;
    state.artwork.kick(&app);
    Ok(n)
}

/// Re-fetch and upgrade all automatic artwork across the entire library.
#[tauri::command]
pub async fn artwork_refresh_all(app: AppHandle, state: State<'_, AppState>) -> CmdResult<usize> {
    let n = state.library.art_refresh_all().await?;
    state.artwork.kick(&app);
    Ok(n)
}

/// Go back to the fetched artwork for this slot.
#[tauri::command]
pub async fn game_art_reset(state: State<'_, AppState>, game_id: i64, kind: String) -> CmdResult<()> {
    if let Some(old) = state.library.custom_art_clear(game_id, art_kind(&kind)?).await? {
        // Only files we created are ever deleted.
        if old.starts_with(&state.custom_art_dir) {
            remove_art_file(&old);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn game_set_hidden(app: AppHandle, state: State<'_, AppState>, game_id: i64, value: bool) -> CmdResult<()> {
    state.library.set_hidden(game_id, value).await?;
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub async fn game_add_manual(
    app: AppHandle,
    state: State<'_, AppState>,
    title: String,
    exe: String,
    args: Vec<String>,
) -> CmdResult<i64> {
    let id = state.library.add_manual(title, exe, args).await?;
    state.artwork.kick(&app);
    state.activity.retarget().await;
    Ok(id)
}

#[tauri::command]
pub async fn game_remove_manual(app: AppHandle, state: State<'_, AppState>, game_id: i64) -> CmdResult<()> {
    state.library.remove_manual(game_id).await?;
    tray::refresh(&app);
    state.activity.retarget().await;
    Ok(())
}

#[tauri::command]
pub async fn game_merge(app: AppHandle, state: State<'_, AppState>, into: i64, from: i64) -> CmdResult<()> {
    state.library.merge_games(into, from).await?;
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub async fn source_split(app: AppHandle, state: State<'_, AppState>, source_id: i64) -> CmdResult<i64> {
    let id = state.library.split_source(source_id).await?;
    tray::refresh(&app);
    Ok(id)
}

/// Launch (or install) and, if enabled, drop the window to the tray so the
/// launcher costs nothing while the game runs.
///
/// Saves are synced first. If both this PC and a backup changed since the
/// last sync, the UI chooses a resolution before anything is launched.
pub async fn launch_and_maybe_hide(
    app: &AppHandle,
    source_id: i64,
    choice: Option<SaveChoice>,
    origin: LaunchOrigin,
) -> CmdResult<Option<SaveConflict>> {
    let state = app.state::<AppState>();
    let generation = state.show_generation.load(Ordering::Acquire);
    if let Some(why) = state.update_jobs.blocked(app, source_id).await {
        return Err(Error::Launch(why));
    }
    match choice {
        Some(choice) => state.saves.resolve_conflict(app, source_id, choice).await?,
        None => match state.saves.before_launch(app, source_id).await {
            Ok(Some(conflict)) => {
                // Only tray launches lack an IPC caller to receive this conflict.
                if matches!(origin, LaunchOrigin::Tray) {
                    state.saves.set_pending(Some(conflict.clone()));
                    let _ = app.emit(EVENT_SAVES_CONFLICT, &conflict);
                    tray::show_main(app);
                }
                return Ok(Some(conflict));
            }
            Ok(None) => {}
            // Never block playing because a backup location is unreachable.
            Err(e) => tracing::warn!(source_id, "pre-launch save sync failed: {e}"),
        },
    }
    state.saves.set_pending(None);
    state.library.launch(source_id).await?;
    state.activity.expect_launch();
    tray::refresh(app);
    // Controller mode keeps its selection and listens for the tracked session to end.
    if !matches!(origin, LaunchOrigin::Controller)
        && state.minimize_on_launch.load(Ordering::Acquire)
        && !app.get_webview_window("main").is_some_and(|w| w.is_fullscreen().unwrap_or(false))
    {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            // Let the IPC reply reach the webview before it is destroyed.
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            let state = app.state::<AppState>();
            if generation == state.show_generation.load(Ordering::Acquire)
                && state.minimize_on_launch.load(Ordering::Acquire)
                && app.get_webview_window("main").is_some_and(|w| !w.is_fullscreen().unwrap_or(false))
            {
                tray::hide_to_tray(&app);
            }
        });
    }
    Ok(None)
}

pub enum LaunchOrigin {
    Desktop,
    Controller,
    Tray,
}

#[tauri::command]
pub async fn source_launch(
    app: AppHandle,
    source_id: i64,
    choice: Option<SaveChoice>,
    keep_window: Option<bool>,
) -> CmdResult<Option<SaveConflict>> {
    let origin = if keep_window.unwrap_or(false) { LaunchOrigin::Controller } else { LaunchOrigin::Desktop };
    launch_and_maybe_hide(&app, source_id, choice, origin).await
}

#[tauri::command]
pub async fn source_uninstall(app: AppHandle, state: State<'_, AppState>, source_id: i64) -> CmdResult<()> {
    if let Some(why) = state.update_jobs.blocked(&app, source_id).await {
        return Err(Error::Unsupported(why));
    }
    state.library.uninstall(source_id).await
}

#[tauri::command]
pub async fn source_open_folder(state: State<'_, AppState>, source_id: i64) -> CmdResult<()> {
    state.library.open_install_folder(source_id).await
}

#[tauri::command]
pub async fn source_set_overrides(
    app: AppHandle,
    state: State<'_, AppState>,
    source_id: i64,
    extra_args: Vec<String>,
    exe_override: Option<String>,
) -> CmdResult<()> {
    state.library.set_overrides(source_id, extra_args, exe_override).await?;
    tray::refresh(&app);
    // An executable override is also how the tracker recognizes the game.
    state.activity.retarget().await;
    Ok(())
}

/// Start this copy without its store's launcher (`true`), through it
/// (`false`), or as the setting says (`null`).
#[tauri::command]
pub async fn source_set_launch_via(state: State<'_, AppState>, source_id: i64, direct: Option<bool>) -> CmdResult<()> {
    state.library.set_launch_via(source_id, direct).await
}

// ---------- collections ----------

#[tauri::command]
pub async fn collections_list(state: State<'_, AppState>) -> CmdResult<Vec<CollectionView>> {
    state.library.collections().await
}

#[tauri::command]
pub async fn collection_create(state: State<'_, AppState>, name: String) -> CmdResult<i64> {
    state.library.create_collection(name).await
}

#[tauri::command]
pub async fn collection_rename(state: State<'_, AppState>, id: i64, name: String) -> CmdResult<()> {
    state.library.rename_collection(id, name).await
}

#[tauri::command]
pub async fn collection_delete(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.library.delete_collection(id).await
}

#[tauri::command]
pub async fn collection_set_member(
    state: State<'_, AppState>,
    collection_id: i64,
    game_id: i64,
    member: bool,
) -> CmdResult<()> {
    state.library.set_in_collection(collection_id, game_id, member).await
}

// ---------- accounts ----------

#[tauri::command]
pub async fn accounts_list(state: State<'_, AppState>) -> CmdResult<Vec<AccountView>> {
    state.library.accounts().await
}

#[tauri::command]
pub async fn account_link(
    app: AppHandle,
    state: State<'_, AppState>,
    platform: PlatformId,
    request: LinkRequest,
) -> CmdResult<AccountSyncReport> {
    let report = state.library.link_account(platform, request).await?;
    state.artwork.kick(&app);
    Ok(report)
}

#[tauri::command]
pub async fn account_unlink(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.library.unlink_account(id).await
}

#[tauri::command]
pub async fn accounts_sync(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Vec<AccountSyncReport>> {
    let reports = state.library.sync_accounts().await?;
    state.artwork.kick(&app);
    Ok(reports)
}

#[tauri::command]
pub async fn steam_local_accounts() -> CmdResult<Vec<ugl_steam::account::LocalSteamAccount>> {
    tokio::task::spawn_blocking(ugl_steam::account::local_accounts).await.map_err(|e| Error::Task(e.to_string()))
}

#[tauri::command]
pub fn epic_login_url() -> String {
    ugl_epic::account::login_url()
}

/// Open an https URL in the default browser. Restricted to the handful of
/// sites the UI legitimately links to.
#[tauri::command]
pub fn open_external(url: String) -> CmdResult<()> {
    const ALLOWED: &[&str] = &[
        "steamcommunity.com",
        "store.steampowered.com",
        "www.epicgames.com",
        "www.steamgriddb.com",
        "discord.com",
        "github.com",
    ];
    let parsed = url::Url::parse(&url).map_err(|e| Error::parse("url", e))?;
    let host_ok = parsed.host_str().is_some_and(|h| ALLOWED.contains(&h));
    if parsed.scheme() != "https" || !host_ok {
        return Err(Error::Unsupported(format!("refusing to open {url}")));
    }
    open::that_detached(parsed.as_str()).map_err(Error::from)
}

// ---------- settings & secrets ----------

#[tauri::command]
pub async fn settings_all(
    state: State<'_, AppState>,
    desktop: State<'_, crate::desktop::Desktop>,
) -> CmdResult<serde_json::Map<String, serde_json::Value>> {
    let mut settings = state.library.all_settings().await?;
    if settings.get("desktop:shortcut").and_then(|v| v.as_str()).is_some_and(|key| !key.is_empty())
        && !desktop.shortcut_active().await
    {
        settings.insert("desktop:shortcut_unavailable".into(), true.into());
    }
    Ok(settings)
}

#[tauri::command]
pub async fn setting_set(
    app: AppHandle,
    state: State<'_, AppState>,
    key: String,
    value: serde_json::Value,
) -> CmdResult<()> {
    let activity = key.starts_with("tracker:") || key.starts_with("discord:");
    let allowed = key == setting_keys::SAVES_AUTO
        || key == setting_keys::SAVES_KEEP
        || key == setting_keys::CLOSE_TO_TRAY
        || key == setting_keys::MINIMIZE_ON_LAUNCH
        || key.starts_with("unofficial_enabled:")
        || key == setting_keys::STORE_EPIC_FREE
        || key == setting_keys::STORE_NOTIFY
        || key == setting_keys::STORE_NOTIFY_WISHLIST
        || key == setting_keys::STORE_AUTO_REFRESH
        || key == setting_keys::STORE_COUNTRY
        || key == setting_keys::LIBRARY_AUTO_SYNC
        || key == setting_keys::LAUNCH_DIRECT
        || key.starts_with("layout:")
        || key.starts_with("ui:")
        || activity;
    if !allowed {
        return Err(Error::Unsupported(format!("unknown setting {key}")));
    }
    if key == setting_keys::DISCORD_CLIENT_ID {
        let id = value.as_str().unwrap_or_default();
        if !id.is_empty() && !ugl_discord::valid_client_id(id) {
            return Err(Error::parse(
                "Discord application ID",
                "expected the 17–20 digit number from the Developer Portal",
            ));
        }
    }
    if key == setting_keys::SAVES_KEEP && !value.as_u64().is_some_and(|n| (1..=100).contains(&n)) {
        return Err(Error::parse("backups to keep", "expected 1–100"));
    }
    if key == setting_keys::TRACKER_IDLE_MINUTES && !value.as_u64().is_some_and(|m| m <= 120) {
        return Err(Error::parse("idle timeout", "expected 0–120 minutes"));
    }
    state.library.set_setting(&key, &value).await?;
    if activity {
        state.activity.load_settings().await;
        tray::refresh(&app);
    }
    let as_bool = value.as_bool().unwrap_or(false);
    if key == setting_keys::CLOSE_TO_TRAY {
        state.close_to_tray.store(as_bool, Ordering::Release);
    } else if key == setting_keys::MINIMIZE_ON_LAUNCH {
        state.minimize_on_launch.store(as_bool, Ordering::Release);
    }
    Ok(())
}

/// Never returns the key itself, only whether one is stored.
#[tauri::command]
pub async fn steamgriddb_key_present(state: State<'_, AppState>) -> CmdResult<bool> {
    let secrets = state.library.secrets();
    tokio::task::spawn_blocking(move || secrets.get(STEAMGRIDDB_API_KEY).map(|v| v.is_some()))
        .await
        .map_err(|e| Error::Task(e.to_string()))?
}

#[tauri::command]
pub async fn steamgriddb_key_set(app: AppHandle, state: State<'_, AppState>, key: Option<String>) -> CmdResult<()> {
    let key = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    if let Some(k) = &key
        && (k.len() != 32 || !k.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(Error::parse("SteamGridDB API key", "expected 32 hexadecimal characters"));
    }
    let secrets = state.library.secrets();
    tokio::task::spawn_blocking(move || match key {
        Some(k) => secrets.set(STEAMGRIDDB_API_KEY, &k),
        None => secrets.delete(STEAMGRIDDB_API_KEY),
    })
    .await
    .map_err(|e| Error::Task(e.to_string()))??;
    // Retry everything that previously had no artwork.
    state.library.art_retry_missing().await?;
    state.artwork.kick(&app);
    Ok(())
}

// ---------- themes ----------

pub fn apply_window_effect(window: &WebviewWindow, effect: WindowEffect) {
    use tauri::window::{Effect, EffectsBuilder};
    let result = match effect {
        WindowEffect::None => window.set_effects(None),
        WindowEffect::Mica => window.set_effects(EffectsBuilder::new().effect(Effect::Mica).build()),
        WindowEffect::Acrylic => window.set_effects(EffectsBuilder::new().effect(Effect::Acrylic).build()),
    };
    if let Err(e) = result {
        tracing::warn!("window effect not applied: {e}");
    }
}

async fn active_theme_id(state: &AppState) -> String {
    state.library.setting(setting_keys::ACTIVE_THEME, crate::theme::DEFAULT_THEME.to_string()).await
}

#[tauri::command]
pub fn theme_list(state: State<'_, AppState>) -> Vec<ThemeSummary> {
    state.themes.list()
}

#[tauri::command]
pub fn theme_get(state: State<'_, AppState>, id: String) -> CmdResult<Theme> {
    state.themes.get(&id)
}

/// The active theme (falls back to the default if it was deleted or broke).
/// Also applies its window effect to the calling window.
#[tauri::command]
pub async fn theme_active(window: WebviewWindow, state: State<'_, AppState>) -> CmdResult<Theme> {
    let id = active_theme_id(&state).await;
    let theme = state.themes.get(&id).or_else(|e| {
        tracing::warn!("active theme {id} unavailable ({e}); using default");
        state.themes.get(crate::theme::DEFAULT_THEME)
    })?;
    apply_window_effect(&window, theme.window.effect);
    Ok(theme)
}

#[tauri::command]
pub async fn theme_set_active(window: WebviewWindow, state: State<'_, AppState>, id: String) -> CmdResult<Theme> {
    let theme = state.themes.get(&id)?;
    state.library.set_setting(setting_keys::ACTIVE_THEME, &id).await?;
    apply_window_effect(&window, theme.window.effect);
    Ok(theme)
}

/// Live preview of an unsaved theme's window effect.
#[tauri::command]
pub fn theme_preview_effect(window: WebviewWindow, effect: WindowEffect) {
    apply_window_effect(&window, effect);
}

#[tauri::command]
pub fn theme_save(app: AppHandle, state: State<'_, AppState>, theme: Theme) -> CmdResult<Theme> {
    let saved = state.themes.save(theme)?;
    let _ = app.emit(EVENT_THEMES_LISTED, ());
    Ok(saved)
}

#[tauri::command]
pub async fn theme_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.themes.delete(&id)?;
    if active_theme_id(&state).await == id {
        state.library.set_setting(setting_keys::ACTIVE_THEME, &crate::theme::DEFAULT_THEME).await?;
    }
    let _ = app.emit(EVENT_THEMES_LISTED, ());
    Ok(())
}

#[tauri::command]
pub fn theme_import(app: AppHandle, state: State<'_, AppState>, path: PathBuf) -> CmdResult<Theme> {
    let theme = state.themes.import(&path)?;
    let _ = app.emit(EVENT_THEMES_LISTED, ());
    Ok(theme)
}

#[tauri::command]
pub fn theme_export(state: State<'_, AppState>, id: String, path: PathBuf) -> CmdResult<()> {
    state.themes.export(&id, &path)
}

/// Turn a picked image into a compact embedded background for a theme.
#[tauri::command]
pub async fn theme_background_from_file(path: PathBuf) -> CmdResult<String> {
    tokio::task::spawn_blocking(move || {
        let meta = std::fs::metadata(&path).map_err(|e| Error::io(&path, e))?;
        if meta.len() > 40 * 1024 * 1024 {
            return Err(Error::parse("background image", "file is larger than 40 MB"));
        }
        let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
        let webp = ugl_artwork::encode_background(&bytes).map_err(|e| Error::parse("background image", e))?;
        Ok(format!("data:image/webp;base64,{}", base64::engine::general_purpose::STANDARD.encode(webp)))
    })
    .await
    .map_err(|e| Error::Task(e.to_string()))?
}

#[tauri::command]
pub fn themes_folder_open(state: State<'_, AppState>) -> CmdResult<()> {
    ugl_core::launch::open_folder(state.themes.dir())
}

// ---------- play activity & stats ----------

#[tauri::command]
pub fn activity_live(state: State<'_, AppState>) -> Vec<crate::activity::LiveSession> {
    state.activity.live()
}

#[tauri::command]
pub fn discord_state(state: State<'_, AppState>) -> crate::activity::DiscordState {
    state.activity.discord_state()
}

#[tauri::command]
pub async fn game_set_presence_hidden(state: State<'_, AppState>, game_id: i64, value: bool) -> CmdResult<()> {
    state.library.set_presence_hidden(game_id, value).await?;
    state.activity.refresh_privacy().await;
    Ok(())
}

/// `range_days = None` is all time; `tz_offset_secs` is the UI's UTC offset (east positive).
#[tauri::command]
pub async fn stats(state: State<'_, AppState>, range_days: Option<u32>, tz_offset_secs: i64) -> CmdResult<Stats> {
    if !(-14 * 3600..=14 * 3600).contains(&tz_offset_secs) {
        return Err(Error::parse("time zone offset", "out of range"));
    }
    state.library.stats(range_days, tz_offset_secs, 10).await
}

#[tauri::command]
pub async fn sessions_recent(state: State<'_, AppState>, limit: usize) -> CmdResult<Vec<SessionView>> {
    state.library.sessions(Some(limit.min(500))).await
}

#[tauri::command]
pub async fn session_delete(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.library.session_delete(id).await
}

/// Write every recorded session to `path` as CSV or JSON.
#[tauri::command]
pub async fn sessions_export(state: State<'_, AppState>, path: PathBuf, format: String) -> CmdResult<usize> {
    let sessions = state.library.sessions(None).await?;
    let body = match format.as_str() {
        "csv" => crate::export::csv(&sessions),
        "json" => crate::export::json(&sessions)?,
        other => return Err(Error::Unsupported(format!("export format {other}"))),
    };
    let n = sessions.len();
    tokio::fs::write(&path, body).await.map_err(|e| Error::io(&path, e))?;
    Ok(n)
}

// ---------- save backup ----------

#[tauri::command]
pub async fn saves_overview(state: State<'_, AppState>) -> CmdResult<SavesOverview> {
    state.saves.overview().await
}

#[tauri::command]
pub async fn saves_manifest_refresh(app: AppHandle) -> CmdResult<()> {
    let saves = std::sync::Arc::clone(&app.state::<AppState>().saves);
    saves.refresh_manifest(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn saves_manifest_search(state: State<'_, AppState>, query: String) -> CmdResult<Vec<String>> {
    let saves = std::sync::Arc::clone(&state.saves);
    tokio::task::spawn_blocking(move || saves.search_manifest(&query)).await.map_err(|e| Error::Task(e.to_string()))?
}

#[tauri::command]
pub async fn saves_backend_add(state: State<'_, AppState>, backend: NewBackend) -> CmdResult<BackendView> {
    state.saves.add_backend(backend).await
}

#[tauri::command]
pub async fn saves_backend_remove(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.saves.remove_backend(id).await
}

#[tauri::command]
pub async fn saves_backend_set_enabled(state: State<'_, AppState>, id: i64, enabled: bool) -> CmdResult<()> {
    state.saves.set_backend_enabled(id, enabled).await
}

#[tauri::command]
pub async fn saves_backend_test(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.saves.test_backend(id).await
}

#[tauri::command]
pub async fn game_saves(state: State<'_, AppState>, game_id: i64) -> CmdResult<GameSaves> {
    state.saves.game(game_id).await
}

#[tauri::command]
pub async fn game_saves_set_prefs(state: State<'_, AppState>, game_id: i64, prefs: SavePrefs) -> CmdResult<()> {
    for p in &prefs.custom_paths {
        if !std::path::Path::new(p).is_absolute() {
            return Err(Error::parse("save location", "must be an absolute path"));
        }
    }
    state.saves.set_prefs(game_id, prefs).await
}

#[tauri::command]
pub async fn game_saves_backup(app: AppHandle, state: State<'_, AppState>, game_id: i64) -> CmdResult<BackupReport> {
    let report = state.saves.backup(game_id, ugl_saves::Reason::Manual).await?;
    let _ = app.emit(crate::saves::EVENT_SAVES_CHANGED, game_id);
    Ok(report)
}

#[tauri::command]
pub async fn game_saves_snapshots(state: State<'_, AppState>, game_id: i64) -> CmdResult<SnapshotList> {
    state.saves.snapshots(game_id).await
}

#[tauri::command]
pub async fn game_saves_restore(
    app: AppHandle,
    state: State<'_, AppState>,
    game_id: i64,
    backend_id: i64,
    snapshot_id: String,
) -> CmdResult<RestoreReport> {
    let report = state.saves.restore(game_id, backend_id, &snapshot_id).await?;
    let _ = app.emit(crate::saves::EVENT_SAVES_CHANGED, game_id);
    Ok(report)
}

#[tauri::command]
pub async fn game_saves_delete_snapshot(
    state: State<'_, AppState>,
    game_id: i64,
    backend_id: i64,
    snapshot_id: String,
) -> CmdResult<()> {
    state.saves.delete_snapshot(game_id, backend_id, &snapshot_id).await
}

/// A conflict found by a tray launch while the window was closed.
#[tauri::command]
pub fn saves_pending_conflict(state: State<'_, AppState>) -> Option<SaveConflict> {
    state.saves.take_pending()
}

#[tauri::command]
pub fn saves_open_history(state: State<'_, AppState>) -> CmdResult<()> {
    let dir = std::path::PathBuf::from(state.saves.overview_history_dir());
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
    ugl_core::launch::open_folder(&dir)
}

// ---------- launcher icons ----------

/// Icons of the installed launchers (Steam, Epic, the Xbox app...), extracted
/// from the programs themselves.
#[tauri::command]
pub async fn platform_icons(state: State<'_, AppState>) -> CmdResult<Vec<crate::icons::PlatformIcon>> {
    let (connectors, dir) = (state.connectors.clone(), state.art_dir.clone());
    tokio::task::spawn_blocking(move || crate::icons::extract_all(&connectors, &dir))
        .await
        .map_err(|e| Error::Task(e.to_string()))
}

// ---------- store ----------

/// Steam/Epic store lists and free games. Cached; `force` refetches.
#[tauri::command]
pub async fn store_feed(app: AppHandle, state: State<'_, AppState>, force: bool) -> CmdResult<ugl_store::StoreFeed> {
    let store = std::sync::Arc::clone(&state.store);
    Ok(store.feed(&app, force).await)
}

/// Search or browse the Steam store (by name, genre tags, price, sort order).
#[tauri::command]
pub async fn store_discover(
    state: State<'_, AppState>,
    query: ugl_store::DiscoverQuery,
) -> CmdResult<ugl_store::DiscoverPage> {
    let store = std::sync::Arc::clone(&state.store);
    store.discover(&query).await.map_err(|detail| Error::Remote { service: "Steam store", detail })
}

/// Games like the ones the user plays most. Cached; `force` recomputes.
#[tauri::command]
pub async fn store_recommendations(state: State<'_, AppState>, force: bool) -> CmdResult<ugl_store::Recommendations> {
    let store = std::sync::Arc::clone(&state.store);
    store.recommendations(force).await.map_err(|detail| Error::Remote { service: "Steam store", detail })
}

/// Open a store page: in the store's launcher when it is installed (the user
/// is signed in there), else in the browser. Purchases happen in the store.
#[tauri::command]
pub fn store_open(app: AppHandle, link: ugl_store::StoreLink, browser: bool) -> CmdResult<()> {
    let launcher = if browser || !crate::store::launcher_installed(&app, link.store()) {
        None
    } else {
        link.launcher_url().map_err(|e| Error::parse("store link", e))?
    };
    let url = match launcher {
        Some(u) => u,
        None => link.web_url().map_err(|e| Error::parse("store link", e))?,
    };
    open::that_detached(&url).map_err(Error::from)?;
    // The user may buy or claim it now: look for it in their library shortly.
    app.state::<AppState>().sync.follow_up(&app);
    Ok(())
}

/// Open the game's own launcher where its update is handled (for games
/// `update_jobs` can't update).
#[tauri::command]
pub async fn source_update(state: State<'_, AppState>, source_id: i64) -> CmdResult<()> {
    let games = state.library.list().await?;
    let source = games
        .iter()
        .flat_map(|g| &g.sources)
        .find(|s| s.id == source_id)
        .ok_or_else(|| Error::NotFound(format!("source {source_id}")))?;
    // The connector's own target (e.g. HoYoPlay on the game's page) first.
    if let Some(open) = source.update.as_ref().and_then(|u| u.open.clone()) {
        // The launcher may raise a UAC prompt; keep that off the async runtime.
        return tokio::task::spawn_blocking(move || ugl_core::launch::run(&open))
            .await
            .map_err(|e| Error::Task(e.to_string()))?;
    }
    match source.platform {
        // Steam's Downloads page: the queued update, with its Update/Resume button.
        PlatformId::Steam => open::that_detached("steam://open/downloads").map_err(Error::from),
        p => Err(Error::Unsupported(format!("{} updates games itself when you start them", p.display_name()))),
    }
}
