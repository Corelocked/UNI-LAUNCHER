// No console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod commands;
mod desktop;
mod export;
mod game_updates;
mod icons;
mod saves;
mod services;
mod store;
mod sync;
mod taskbar;
mod theme;
mod tray;
mod update_jobs;

use services::ArtworkService;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tauri::{Emitter, Manager, RunEvent};
use ugl_core::PlatformConnector;
use ugl_core::account::AccountConnector;
use ugl_core::library::{Library, setting_keys};
use ugl_core::paths::AppPaths;
use ugl_core::secrets::KeyringStore;

pub struct AppState {
    pub library: Arc<Library>,
    pub http: reqwest::Client,
    pub themes: theme::ThemeStore,
    pub artwork: ArtworkService,
    pub activity: Arc<activity::ActivityService>,
    pub saves: Arc<saves::SavesService>,
    pub store: Arc<store::StoreService>,
    pub sync: Arc<sync::LibrarySync>,
    pub update_jobs: Arc<update_jobs::UpdateJobs>,
    pub connectors: Vec<Arc<dyn PlatformConnector>>,
    pub art_dir: std::path::PathBuf,
    /// Artwork the user picked; in the data dir because it can't be refetched.
    pub custom_art_dir: std::path::PathBuf,
    pub close_to_tray: AtomicBool,
    pub minimize_on_launch: AtomicBool,
    /// Set when we destroy the window on purpose (e.g. game launch), so the
    /// resulting "all windows closed" does not quit the app.
    pub keep_alive: AtomicBool,
    pub show_generation: AtomicU64,
    pub quitting: AtomicBool,
    _theme_watcher: Option<notify::RecommendedWatcher>,
}

/// Event emitted when a library scan finishes; payload is `Vec<PlatformScan>`.
pub const EVENT_SCAN_FINISHED: &str = "library://scan-finished";

/// Keychain service name for all stored secrets.
const KEYCHAIN_SERVICE: &str = "dev.ugl.launcher";

fn connectors() -> Vec<Arc<dyn PlatformConnector>> {
    vec![
        Arc::new(ugl_steam::SteamConnector::default()),
        Arc::new(ugl_riot::RiotConnector::default()),
        Arc::new(ugl_epic::EpicConnector::default()),
        Arc::new(ugl_xbox::XboxConnector),
        Arc::new(ugl_minecraft::MinecraftConnector::default()),
        Arc::new(ugl_curseforge::CurseForgeConnector::default()),
        Arc::new(ugl_oneclient::OneClientConnector::default()),
        Arc::new(ugl_minecraft_clients::ModrinthConnector::default()),
        Arc::new(ugl_minecraft_clients::PrismConnector::default()),
        Arc::new(ugl_minecraft_clients::MultimcConnector::default()),
        Arc::new(ugl_minecraft_clients::AtlauncherConnector::default()),
        Arc::new(ugl_minecraft_clients::GdlauncherConnector::default()),
        Arc::new(ugl_minecraft_clients::FtbConnector::default()),
        Arc::new(ugl_minecraft_clients::TechnicConnector::default()),
        Arc::new(ugl_gog::GogConnector::default()),
        Arc::new(ugl_ea::EaConnector::default()),
        Arc::new(ugl_ubisoft::UbisoftConnector::default()),
        Arc::new(ugl_battlenet::BattlenetConnector::default()),
        Arc::new(ugl_itch::ItchConnector::default()),
        Arc::new(ugl_amazon::AmazonConnector::default()),
        Arc::new(ugl_hoyoplay::HoyoplayConnector::default()),
        Arc::new(ugl_kuro::KuroConnector::default()),
        Arc::new(ugl_gryphline::GryphlineConnector::default()),
        Arc::new(ugl_infold::InfoldConnector::default()),
    ]
}

fn account_connectors(http: &reqwest::Client) -> Vec<Arc<dyn AccountConnector>> {
    vec![
        Arc::new(ugl_steam::account::SteamAccount::new(http.clone())),
        Arc::new(ugl_epic::account::EpicAccount::new(http.clone())),
    ]
}

/// Watch the user themes folder; when the active theme's file changes on
/// disk (e.g. edited in a text editor), push it to the UI.
fn watch_themes(app: &tauri::AppHandle, dir: &std::path::Path) -> Option<notify::RecommendedWatcher> {
    use notify::{RecursiveMode, Watcher};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<std::path::PathBuf>();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(event) = res {
            for path in event.paths {
                if path.extension().is_some_and(|e| e == "theme") {
                    let _ = tx.send(path);
                }
            }
        }
    })
    .map_err(|e| tracing::warn!("theme watcher unavailable: {e}"))
    .ok()?;
    watcher.watch(dir, RecursiveMode::NonRecursive).map_err(|e| tracing::warn!("theme watch failed: {e}")).ok()?;

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(first) = rx.recv().await {
            // Editors write in bursts; settle before reloading.
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let mut changed = vec![first];
            while let Ok(p) = rx.try_recv() {
                changed.push(p);
            }
            let state = app.state::<AppState>();
            let active: String =
                state.library.setting(setting_keys::ACTIVE_THEME, theme::DEFAULT_THEME.to_string()).await;
            let _ = app.emit(commands::EVENT_THEMES_LISTED, ());
            if changed.iter().any(|p| p.file_stem().is_some_and(|s| s == active.as_str())) {
                match state.themes.get(&active) {
                    Ok(t) => {
                        let _ = app.emit(commands::EVENT_THEME_CHANGED, t);
                    }
                    Err(e) => tracing::warn!("active theme failed to reload: {e}"),
                }
            }
        }
    });
    Some(watcher)
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,ugl=debug".into()),
        )
        .init();

    if taskbar::from_installer() {
        return;
    }
    let mut context = tauri::generate_context!();
    if std::env::args_os().any(|arg| arg == "--tray") {
        context.config_mut().app.windows[0].create = false;
    }
    let app = tauri::Builder::default()
        .manage(desktop::Desktop::default())
        // Must be first: a second launch just focuses the running instance.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| tray::show_main(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let paths = AppPaths::resolve()?;
            tracing::info!(db = %paths.database().display(), "opening library");
            let conn = ugl_core::db::open(&paths.database())?;
            let http = reqwest::Client::builder()
                .user_agent(concat!("UniLauncher/", env!("CARGO_PKG_VERSION")))
                .timeout(std::time::Duration::from_secs(30))
                .build()?;
            let platform_connectors = connectors();
            let library = Arc::new(Library::new(
                conn,
                platform_connectors.clone(),
                account_connectors(&http),
                Arc::new(KeyringStore::new(KEYCHAIN_SERVICE)),
            ));

            // Cached artwork is served to the webview through the asset protocol,
            // scoped to exactly the cache folder.
            let art_dir = paths.cache_dir.join("art");
            std::fs::create_dir_all(&art_dir)?;
            app.asset_protocol_scope().allow_directory(&art_dir, false)?;
            let custom_art_dir = paths.data_dir.join("custom-art");
            std::fs::create_dir_all(&custom_art_dir)?;
            app.asset_protocol_scope().allow_directory(&custom_art_dir, false)?;

            let themes = theme::ThemeStore::new(paths.data_dir.join("themes"))?;
            let watcher = watch_themes(app.handle(), themes.dir());
            let (close_to_tray, minimize_on_launch) = tauri::async_runtime::block_on(async {
                (
                    library.setting(setting_keys::CLOSE_TO_TRAY, true).await,
                    library.setting(setting_keys::MINIMIZE_ON_LAUNCH, true).await,
                )
            });
            // Sessions left open by a previous run end at their last checkpoint.
            let stale = tauri::async_runtime::block_on(library.sessions_close_stale())?;
            if stale > 0 {
                tracing::info!(stale, "closed sessions from the previous run");
            }
            let activity = activity::ActivityService::start(app.handle(), Arc::clone(&library));
            let saves = saves::SavesService::new(Arc::clone(&library), &paths.data_dir, &paths.cache_dir);
            saves.start(app.handle());
            let library_sync = sync::LibrarySync::new();
            let store = store::StoreService::new(Arc::clone(&library), &paths.cache_dir);
            std::fs::create_dir_all(store.image_dir())?;
            app.asset_protocol_scope().allow_directory(store.image_dir(), false)?;
            std::fs::create_dir_all(store.discover_dir())?;
            app.asset_protocol_scope().allow_directory(store.discover_dir(), false)?;
            app.manage(AppState {
                activity: Arc::clone(&activity),
                saves,
                store: Arc::clone(&store),
                sync: Arc::clone(&library_sync),
                update_jobs: Arc::default(),
                connectors: platform_connectors,
                art_dir: art_dir.clone(),
                custom_art_dir,
                library: Arc::clone(&library),
                http,
                themes,
                artwork: ArtworkService::new(Arc::clone(&library), paths.cache_dir.clone()),
                close_to_tray: AtomicBool::new(close_to_tray),
                minimize_on_launch: AtomicBool::new(minimize_on_launch),
                keep_alive: AtomicBool::new(false),
                show_generation: AtomicU64::new(0),
                quitting: AtomicBool::new(false),
                _theme_watcher: watcher,
            });
            tray::create(app.handle())?;
            let shortcut = tauri::async_runtime::block_on(library.setting("desktop:shortcut", String::new()));
            if !shortcut.is_empty()
                && let Err(e) = tauri::async_runtime::block_on(desktop::shortcut_set(app.handle().clone(), shortcut))
            {
                tracing::warn!("shortcut unavailable: {e}");
            }
            store.start(app.handle());
            library_sync.start(app.handle());

            // Startup refresh in the background: the UI renders the cached
            // library immediately and updates as events arrive.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                activity.load_settings().await;
                let result = if library.setting(setting_keys::LIBRARY_AUTO_SYNC, true).await {
                    library_sync.refresh_all(&handle).await.map(|_| ())
                } else {
                    library_sync.scan_local(&handle).await
                };
                if let Err(e) = result {
                    tracing::error!("startup refresh failed: {e}");
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            desktop::take_quick,
            desktop::startup_mode,
            desktop::shortcut_set,
            desktop::storage_report,
            taskbar::taskbar_state,
            taskbar::taskbar_do,
            commands::library_backup,
            commands::library_restore,
            commands::game_edit,
            commands::import_titles,
            commands::retry_account,
            commands::platforms,
            commands::library_list,
            commands::library_scan,
            commands::library_search,
            commands::game_set_favorite,
            commands::game_art_set,
            commands::game_art_set_url,
            commands::game_art_search,
            commands::game_art_refresh,
            commands::game_art_reset,
            commands::artwork_refresh_all,
            commands::game_set_hidden,
            commands::game_add_manual,
            commands::game_remove_manual,
            commands::game_merge,
            commands::source_split,
            commands::source_launch,
            commands::source_uninstall,
            commands::source_update,
            commands::source_set_launch_via,
            update_jobs::update_jobs,
            update_jobs::source_update_plan,
            update_jobs::source_update_start,
            update_jobs::source_update_pause,
            update_jobs::source_update_discard,
            commands::source_open_folder,
            commands::source_set_overrides,
            commands::collections_list,
            commands::collection_create,
            commands::collection_rename,
            commands::collection_delete,
            commands::collection_set_member,
            commands::accounts_list,
            commands::account_link,
            commands::account_unlink,
            commands::accounts_sync,
            commands::steam_local_accounts,
            commands::epic_login_url,
            commands::open_external,
            commands::settings_all,
            commands::setting_set,
            commands::steamgriddb_key_present,
            commands::steamgriddb_key_set,
            commands::theme_list,
            commands::theme_get,
            commands::theme_active,
            commands::theme_set_active,
            commands::theme_preview_effect,
            commands::theme_save,
            commands::theme_delete,
            commands::theme_import,
            commands::theme_export,
            commands::theme_background_from_file,
            commands::themes_folder_open,
            commands::activity_live,
            commands::discord_state,
            commands::game_set_presence_hidden,
            commands::stats,
            commands::sessions_recent,
            commands::session_delete,
            commands::sessions_export,
            commands::saves_overview,
            commands::saves_manifest_refresh,
            commands::saves_manifest_search,
            commands::saves_backend_add,
            commands::saves_backend_remove,
            commands::saves_backend_set_enabled,
            commands::saves_backend_test,
            commands::game_saves,
            commands::game_saves_set_prefs,
            commands::game_saves_backup,
            commands::game_saves_snapshots,
            commands::game_saves_restore,
            commands::game_saves_delete_snapshot,
            commands::saves_pending_conflict,
            commands::saves_open_history,
            commands::platform_icons,
            commands::store_feed,
            commands::store_open,
            commands::store_discover,
            commands::store_recommendations,
        ])
        .build(context)
        .expect("error while building the launcher");

    app.run(|app, event| match event {
        RunEvent::WindowEvent { event: tauri::WindowEvent::Focused(true), .. } => {
            let sync = Arc::clone(&app.state::<AppState>().sync);
            sync.on_focus(app);
        }
        RunEvent::ExitRequested { code: None, api, .. } => {
            // The last window closed. Stay in the tray unless the user quit.
            let state = app.state::<AppState>();
            let deliberate = state.keep_alive.swap(false, Ordering::AcqRel);
            if !state.quitting.load(Ordering::Acquire) && (deliberate || state.close_to_tray.load(Ordering::Acquire)) {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            // Save sessions of games still running before the process ends.
            let activity = Arc::clone(&app.state::<AppState>().activity);
            tauri::async_runtime::block_on(activity.shutdown());
        }
        _ => {}
    });
}
