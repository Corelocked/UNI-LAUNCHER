//! Play activity: glues the process tracker to session storage, the UI, the
//! tray and Discord Rich Presence.
//!
//! The tracker thread emits events into a channel; one async task persists
//! them in order and updates everything else. All of this keeps running while
//! the window is destroyed and the app sits in the tray.

use serde::Serialize;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};
use ugl_core::PlatformId;
use ugl_core::library::{Library, setting_keys as keys};
use ugl_discord::{Activity, Presence, Status};
use ugl_tracker::{Tracker, TrackerEvent};

pub const EVENT_LIVE: &str = "tracker://live";

/// A confirmed, currently running session.
#[derive(Debug, Clone, Serialize)]
pub struct LiveSession {
    pub source_id: i64,
    pub game_id: i64,
    pub title: String,
    pub platform: PlatformId,
    pub started_at: i64,
    /// Not broadcast to Discord (per-game privacy).
    pub presence_hidden: bool,
    image_url: Option<String>,
}

#[derive(Debug, Clone)]
struct Prefs {
    discord_enabled: bool,
    client_id: Option<String>,
    show_title: bool,
    show_platform: bool,
    show_elapsed: bool,
    stealth: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            discord_enabled: false,
            client_id: None,
            show_title: true,
            show_platform: true,
            show_elapsed: true,
            stealth: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscordState {
    pub status: Status,
    pub enabled: bool,
    pub stealth: bool,
}

pub struct ActivityService {
    library: Arc<Library>,
    http: reqwest::Client,
    tracker: Mutex<Option<Tracker>>,
    presence: Option<Presence>,
    live: Mutex<Vec<LiveSession>>,
    prefs: Mutex<Prefs>,
}

impl ActivityService {
    pub fn start(app: &AppHandle, library: Arc<Library>) -> Arc<Self> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let tracker = Tracker::spawn(move |e| {
            let _ = tx.send(e);
        })
        .map_err(|e| tracing::error!("tracker thread failed to start: {e}"))
        .ok();
        let presence = Presence::spawn().map_err(|e| tracing::error!("discord thread failed to start: {e}")).ok();
        let svc = Arc::new(Self {
            library,
            http: reqwest::Client::builder()
                .user_agent(concat!("UniLauncher/", env!("CARGO_PKG_VERSION")))
                .timeout(std::time::Duration::from_secs(10))
                .build()
                .unwrap_or_default(),
            tracker: Mutex::new(tracker),
            presence,
            live: Mutex::new(Vec::new()),
            prefs: Mutex::new(Prefs::default()),
        });

        let (me, app) = (Arc::clone(&svc), app.clone());
        tauri::async_runtime::spawn(async move {
            while let Some(event) = rx.recv().await {
                me.handle(&app, event).await;
            }
        });
        svc
    }

    async fn handle(&self, app: &AppHandle, event: TrackerEvent) {
        let lib = &self.library;
        let result = match event {
            TrackerEvent::Started { source_id, started_at } => {
                let opened = lib.session_open(source_id, started_at).await;
                match lib.presence_info(source_id).await {
                    Ok(Some(mut info)) => {
                        tracing::info!(title = %info.title, "session started");
                        // Images cached from local files have no public URL; Steam's CDN does.
                        if info.image_url.is_none()
                            && info.platform == PlatformId::Steam
                            && let Ok(appid) = info.platform_game_id.parse()
                        {
                            info.image_url = ugl_artwork::steam_cover_url(&self.http, appid).await;
                        }
                        self.live.lock().expect("live lock").push(LiveSession {
                            source_id,
                            game_id: info.game_id,
                            title: info.title,
                            platform: info.platform,
                            started_at,
                            presence_hidden: info.hidden,
                            image_url: info.image_url,
                        });
                    }
                    Ok(None) => {}
                    Err(e) => tracing::warn!("presence info: {e}"),
                }
                self.after_change(app);
                opened
            }
            TrackerEvent::Progress { source_id, started_at, at, active_secs, idle_secs } => {
                lib.session_progress(source_id, started_at, at, active_secs, idle_secs).await
            }
            TrackerEvent::Ended { source_id, started_at, ended_at, active_secs, idle_secs } => {
                let closed =
                    lib.session_close(source_id, started_at, ended_at, active_secs, idle_secs).await.map(|_| ());
                tracing::info!(source_id, active_secs, idle_secs, "session ended");
                {
                    use tauri::Manager;
                    app.state::<crate::AppState>().saves.after_session(app, source_id);
                }
                self.live
                    .lock()
                    .expect("live lock")
                    .retain(|l| !(l.source_id == source_id && l.started_at == started_at));
                self.after_change(app);
                crate::tray::refresh(app);
                closed
            }
        };
        if let Err(e) = result {
            tracing::error!("could not record session: {e}");
        }
    }

    fn after_change(&self, app: &AppHandle) {
        self.update_presence();
        let live = self.live();
        crate::tray::set_playing(app, live.last().map(|l| l.title.as_str()));
        let _ = app.emit(EVENT_LIVE, &live);
    }

    pub fn live(&self) -> Vec<LiveSession> {
        self.live.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// Re-read tracker and Discord preferences from settings and apply them.
    pub async fn load_settings(&self) {
        let lib = &self.library;
        let tracking: bool = lib.setting(keys::TRACKER_ENABLED, true).await;
        let idle_minutes: u64 = lib.setting(keys::TRACKER_IDLE_MINUTES, 5).await;
        let client_id: String = lib.setting(keys::DISCORD_CLIENT_ID, String::new()).await;
        let prefs = Prefs {
            discord_enabled: lib.setting(keys::DISCORD_ENABLED, false).await,
            client_id: Some(client_id).filter(|id| ugl_discord::valid_client_id(id)),
            show_title: lib.setting(keys::DISCORD_SHOW_TITLE, true).await,
            show_platform: lib.setting(keys::DISCORD_SHOW_PLATFORM, true).await,
            show_elapsed: lib.setting(keys::DISCORD_SHOW_ELAPSED, true).await,
            stealth: lib.setting(keys::DISCORD_STEALTH, false).await,
        };
        if let Some(t) = self.tracker.lock().expect("tracker lock").as_ref() {
            t.set_enabled(tracking);
            t.set_idle_threshold((idle_minutes > 0).then_some(idle_minutes * 60));
        }
        if let Some(p) = &self.presence {
            p.configure(prefs.client_id.clone().filter(|_| prefs.discord_enabled));
        }
        *self.prefs.lock().expect("prefs lock") = prefs;
        self.update_presence();
    }

    /// Reload what to watch for (after a scan or library edit).
    pub async fn retarget(&self) {
        match self.library.track_targets().await {
            Ok(targets) => {
                tracing::debug!(count = targets.len(), "tracker targets");
                if let Some(t) = self.tracker.lock().expect("tracker lock").as_ref() {
                    t.set_targets(targets);
                }
            }
            Err(e) => tracing::warn!("could not load tracker targets: {e}"),
        }
    }

    pub fn expect_launch(&self) {
        if let Some(t) = self.tracker.lock().expect("tracker lock").as_ref() {
            t.expect_launch();
        }
    }

    /// Per-game privacy changed: refresh cached flags and presence.
    pub async fn refresh_privacy(&self) {
        let ids: Vec<i64> = self.live().iter().map(|l| l.source_id).collect();
        for id in ids {
            if let Ok(Some(info)) = self.library.presence_info(id).await
                && let Some(l) = self.live.lock().expect("live lock").iter_mut().find(|l| l.source_id == id)
            {
                l.presence_hidden = info.hidden;
            }
        }
        self.update_presence();
    }

    pub fn discord_state(&self) -> DiscordState {
        let prefs = self.prefs.lock().map(|p| p.clone()).unwrap_or_default();
        DiscordState {
            status: self.presence.as_ref().map(Presence::status).unwrap_or(Status::Off),
            enabled: prefs.discord_enabled && prefs.client_id.is_some(),
            stealth: prefs.stealth,
        }
    }

    fn update_presence(&self) {
        let Some(presence) = &self.presence else {
            return;
        };
        let prefs = self.prefs.lock().map(|p| p.clone()).unwrap_or_default();
        // Most recently started session that may be shown.
        let live = self.live();
        let current = live.iter().rev().find(|l| !l.presence_hidden);
        let activity = match current {
            Some(l) if prefs.discord_enabled && !prefs.stealth => Some(build_activity(l, &prefs)),
            _ => None,
        };
        presence.set(activity);
    }

    /// Stop tracking and persist sessions still running (app exit).
    pub async fn shutdown(&self) {
        let tracker = self.tracker.lock().expect("tracker lock").take();
        let Some(tracker) = tracker else { return };
        let ended = tokio::task::spawn_blocking(move || tracker.shutdown()).await.unwrap_or_default();
        for e in ended {
            if let TrackerEvent::Ended { source_id, started_at, ended_at, active_secs, idle_secs } = e
                && let Err(err) =
                    self.library.session_close(source_id, started_at, ended_at, active_secs, idle_secs).await
            {
                tracing::error!("could not save session on exit: {err}");
            }
        }
    }
}

fn build_activity(l: &LiveSession, prefs: &Prefs) -> Activity {
    if !prefs.show_title {
        return Activity {
            details: Some("Playing a game".into()),
            start: prefs.show_elapsed.then_some(l.started_at),
            ..Default::default()
        };
    }
    let platform =
        (prefs.show_platform && l.platform != PlatformId::Manual).then(|| format!("on {}", l.platform.display_name()));
    Activity {
        details: Some(l.title.clone()),
        state: platform,
        start: prefs.show_elapsed.then_some(l.started_at),
        large_image: l.image_url.clone(),
        large_text: Some(l.title.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> LiveSession {
        LiveSession {
            source_id: 1,
            game_id: 1,
            title: "Hades".into(),
            platform: PlatformId::Steam,
            started_at: 100,
            presence_hidden: false,
            image_url: Some("https://x/y.jpg".into()),
        }
    }

    #[test]
    fn privacy_toggles_shape_the_activity() {
        let full = build_activity(&session(), &Prefs { discord_enabled: true, ..Default::default() });
        assert_eq!(full.details.as_deref(), Some("Hades"));
        assert_eq!(full.state.as_deref(), Some("on Steam"));
        assert_eq!(full.start, Some(100));

        let anon = build_activity(
            &session(),
            &Prefs { discord_enabled: true, show_title: false, show_elapsed: false, ..Default::default() },
        );
        assert_eq!(anon.details.as_deref(), Some("Playing a game"));
        assert!(anon.large_image.is_none() && anon.state.is_none() && anon.start.is_none());
    }
}
