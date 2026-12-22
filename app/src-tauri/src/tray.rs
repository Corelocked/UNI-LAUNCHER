//! System tray and main-window lifecycle.
//!
//! Low idle cost: when the window is closed (or a game is launched with
//! "minimize on launch"), the webview is *destroyed*, not hidden, so its
//! renderer process and memory go away. Only the Rust core and the tray icon
//! stay resident. Reopening rebuilds the window from config (~0.5 s).

use crate::AppState;
use std::sync::atomic::Ordering;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewWindowBuilder};

const TRAY_ID: &str = "main";
const RECENT_LIMIT: usize = 6;

pub fn show_main(app: &AppHandle) {
    // Cancel any delayed hide scheduled by a previous launch.
    if let Some(state) = app.try_state::<AppState>() {
        state.show_generation.fetch_add(1, Ordering::AcqRel);
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let Some(config) = app.config().app.windows.first().cloned() else {
        return;
    };
    match WebviewWindowBuilder::from_config(app, &config).and_then(|b| b.build()) {
        Ok(w) => {
            let _ = w.set_focus();
        }
        Err(e) => tracing::error!("could not recreate main window: {e}"),
    }
}

/// Destroy the main window but keep running in the tray.
pub fn hide_to_tray(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        app.state::<AppState>().keep_alive.store(true, Ordering::Release);
        let _ = w.destroy();
    }
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app, &[])?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Uni Launcher")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    refresh(app);
    Ok(())
}

/// Rebuild the "recently played" part of the tray menu.
pub fn refresh(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let recent = match app.state::<AppState>().library.recent(RECENT_LIMIT).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("tray: could not load recent games: {e}");
                return;
            }
        };
        let Some(tray) = app.tray_by_id(TRAY_ID) else {
            return;
        };
        match build_menu(&app, &recent) {
            Ok(menu) => {
                let _ = tray.set_menu(Some(menu));
            }
            Err(e) => tracing::warn!("tray: menu build failed: {e}"),
        }
    });
}

/// Tooltip shows what is being played.
pub fn set_playing(app: &AppHandle, title: Option<&str>) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let tip = match title {
            Some(t) => format!("Uni Launcher · playing {t}"),
            None => "Uni Launcher".to_string(),
        };
        let _ = tray.set_tooltip(Some(tip));
    }
}

fn build_menu(app: &AppHandle, recent: &[(i64, String)]) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "open", "Open launcher", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "quick", "Quick launch", true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let discord = app.try_state::<AppState>().map(|s| s.activity.discord_state());
    if recent.is_empty() {
        menu.append(&MenuItem::with_id(app, "none", "No recent games", false, None::<&str>)?)?;
    }
    for (source_id, title) in recent {
        let label: String = if title.chars().count() > 40 {
            format!("{}…", title.chars().take(39).collect::<String>())
        } else {
            title.clone()
        };
        menu.append(&MenuItem::with_id(app, format!("launch:{source_id}"), label, true, None::<&str>)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    if let Some(d) = discord.filter(|d| d.enabled) {
        menu.append(&CheckMenuItem::with_id(
            app,
            "stealth",
            "Hide activity from Discord",
            true,
            d.stealth,
            None::<&str>,
        )?)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    menu.append(&MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?)?;
    Ok(menu)
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "open" => show_main(app),
        "quick" => crate::desktop::quick(app),
        "stealth" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app.state::<AppState>();
                let on = !state.activity.discord_state().stealth;
                if let Err(e) = state.library.set_setting(ugl_core::library::setting_keys::DISCORD_STEALTH, &on).await {
                    tracing::warn!("stealth toggle failed: {e}");
                    return;
                }
                state.activity.load_settings().await;
                let _ = app.emit(crate::commands::EVENT_SETTINGS_CHANGED, ());
                refresh(&app);
            });
        }
        "quit" => {
            app.state::<AppState>().quitting.store(true, Ordering::Release);
            app.exit(0);
        }
        other => {
            if let Some(source_id) = other.strip_prefix("launch:").and_then(|s| s.parse::<i64>().ok()) {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = crate::commands::launch_and_maybe_hide(
                        &app,
                        source_id,
                        None,
                        crate::commands::LaunchOrigin::Tray,
                    )
                    .await
                    {
                        tracing::error!("tray launch failed: {e}");
                    }
                });
            }
        }
    }
}
