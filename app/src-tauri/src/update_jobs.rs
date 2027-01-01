//! Game updates this app downloads and installs itself (see `ugl-updater`).
//!
//! The UI asks for a plan (sizes), the user confirms, and a background job
//! runs until it is done, paused or fails. Progress goes to the UI as events.
//! Nothing starts without the user's click, and nothing resumes by itself.

use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use ugl_core::{Error, UpdateFeed};
use ugl_updater::{Plan, Progress, Source};

use crate::AppState;

/// Payload: every current job (`Vec<JobView>`).
pub const EVENT_JOBS: &str = "updates://jobs";
const TICK: Duration = Duration::from_secs(1);
/// Left free on the drive besides what the update itself needs.
const SPARE_SPACE: u64 = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preparing,
    Downloading,
    /// Everything is downloaded; the game has to be closed first.
    WaitingForGame,
    Installing,
    Paused,
    Failed,
}

impl Phase {
    fn running(self) -> bool {
        !matches!(self, Self::Paused | Self::Failed)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct JobView {
    pub source_id: i64,
    pub title: String,
    pub phase: Phase,
    pub version: Option<String>,
    pub downloaded: u64,
    pub total: u64,
    /// Bytes per second, averaged over the last few seconds.
    pub speed: u64,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PlanView {
    pub from: String,
    pub to: String,
    pub download_bytes: u64,
    pub disk_bytes: u64,
    /// An interrupted install only has to be finished.
    pub finish_only: bool,
}

struct Job {
    view: JobView,
    progress: Arc<Progress>,
}

#[derive(Default)]
pub struct UpdateJobs {
    jobs: Mutex<HashMap<i64, Job>>,
    /// The plan the user is being asked about.
    plans: Mutex<HashMap<i64, Arc<Plan>>>,
}

struct Target {
    title: String,
    dir: PathBuf,
    installed: String,
    source: Source,
}

async fn target(app: &AppHandle, source_id: i64) -> Result<Target, Error> {
    let (check, dir, title) = app.state::<AppState>().library.update_target(source_id).await?;
    if !check.feed.in_app() {
        return Err(Error::Unsupported("this game can only be updated in its own launcher".into()));
    }
    let UpdateFeed::Hoyoplay { url, biz } = check.feed;
    Ok(Target { title, dir, installed: check.installed_version, source: Source { branches_url: url, biz } })
}

fn failed(e: ugl_updater::Error) -> Error {
    Error::Unsupported(e.to_string())
}

/// HoYoPlay marks the game's config while it downloads; two updaters at once
/// would fight over the same files.
fn launcher_busy(dir: &Path) -> bool {
    let config = std::fs::read_to_string(dir.join("config.ini")).unwrap_or_default();
    config
        .lines()
        .filter_map(|l| l.split_once('='))
        .any(|(key, value)| key.trim() == "downloading_mode" && !value.trim().is_empty())
}

impl UpdateJobs {
    pub fn list(&self) -> Vec<JobView> {
        let mut all: Vec<_> = self.jobs.lock().expect("update jobs").values().map(|j| j.view.clone()).collect();
        all.sort_by_key(|j| j.source_id);
        all
    }

    fn phase(&self, source_id: i64) -> Option<Phase> {
        self.jobs.lock().expect("update jobs").get(&source_id).map(|j| j.view.phase)
    }

    fn emit(&self, app: &AppHandle) {
        let _ = app.emit(EVENT_JOBS, self.list());
    }

    fn change(&self, app: &AppHandle, source_id: i64, f: impl FnOnce(&mut JobView)) {
        if let Some(job) = self.jobs.lock().expect("update jobs").get_mut(&source_id) {
            f(&mut job.view);
        }
        self.emit(app);
    }

    /// Why this copy must not be started or uninstalled right now, if so.
    pub async fn blocked(&self, app: &AppHandle, source_id: i64) -> Option<String> {
        if self.phase(source_id) == Some(Phase::Installing) {
            return Some("an update is being installed; it will be ready in a moment".into());
        }
        let (_, dir, _) = app.state::<AppState>().library.update_target(source_id).await.ok()?;
        ugl_updater::pending_install(&dir)
            .map(|v| format!("the update to {v} was interrupted halfway; press Update to finish it first"))
    }

    pub async fn plan(&self, app: &AppHandle, source_id: i64) -> Result<PlanView, Error> {
        let t = target(app, source_id).await?;
        if let Some(to) = ugl_updater::pending_install(&t.dir) {
            return Ok(PlanView { from: t.installed, to, download_bytes: 0, disk_bytes: 0, finish_only: true });
        }
        let http = app.state::<AppState>().http.clone();
        let plan = ugl_updater::plan(&http, &t.source, &t.dir, &t.installed).await.map_err(failed)?;
        let view = PlanView {
            from: plan.from.clone(),
            to: plan.to.clone(),
            download_bytes: plan.download_bytes,
            disk_bytes: plan.disk_bytes,
            finish_only: false,
        };
        self.plans.lock().expect("update plans").insert(source_id, Arc::new(plan));
        Ok(view)
    }

    /// Start or resume the update the user agreed to.
    pub async fn start(self: &Arc<Self>, app: &AppHandle, source_id: i64) -> Result<(), Error> {
        let t = target(app, source_id).await?;
        let progress = Arc::new(Progress::default());
        {
            let mut jobs = self.jobs.lock().expect("update jobs");
            if jobs.get(&source_id).is_some_and(|j| j.view.phase.running()) {
                return Ok(());
            }
            let previous = jobs.get(&source_id).map(|j| (j.view.downloaded, j.view.total)).unwrap_or_default();
            let view = JobView {
                source_id,
                title: t.title.clone(),
                phase: Phase::Preparing,
                version: None,
                downloaded: previous.0,
                total: previous.1,
                speed: 0,
                error: None,
            };
            jobs.insert(source_id, Job { view, progress: Arc::clone(&progress) });
        }
        self.emit(app);
        let (this, app) = (Arc::clone(self), app.clone());
        tauri::async_runtime::spawn(async move {
            match this.run(&app, source_id, &t, &progress).await {
                Ok(version) => {
                    tracing::info!("{} updated to {version}", t.title);
                    this.jobs.lock().expect("update jobs").remove(&source_id);
                    let state = app.state::<AppState>();
                    if let Err(e) = state.sync.scan_local(&app).await {
                        tracing::warn!("rescan after an update failed: {e}");
                    }
                    this.emit(&app);
                }
                Err(ugl_updater::Error::Stopped) => this.change(&app, source_id, |v| {
                    v.phase = Phase::Paused;
                    v.speed = 0;
                }),
                Err(e) => {
                    tracing::warn!("updating {} failed: {e}", t.title);
                    this.change(&app, source_id, |v| {
                        v.phase = Phase::Failed;
                        v.speed = 0;
                        v.error = Some(e.to_string());
                    });
                }
            }
        });
        Ok(())
    }

    async fn run(
        &self,
        app: &AppHandle,
        source_id: i64,
        t: &Target,
        progress: &Arc<Progress>,
    ) -> ugl_updater::Result<String> {
        if launcher_busy(&t.dir) {
            return Err(ugl_updater::Error::Unsupported("HoYoPlay is already downloading this game".into()));
        }
        // Permission problems should show now, not after hours of downloading.
        match ready(&t.dir).await {
            Err(ugl_updater::Error::GameRunning) | Ok(()) => {}
            Err(e) => return Err(e),
        }
        let plan = if ugl_updater::pending_install(&t.dir).is_some() {
            None
        } else {
            let http = app.state::<AppState>().http.clone();
            let asked = self.plans.lock().expect("update plans").remove(&source_id);
            let plan = match asked.filter(|p| p.from == t.installed) {
                Some(plan) => plan,
                None => Arc::new(ugl_updater::plan(&http, &t.source, &t.dir, &t.installed).await?),
            };
            let free = crate::desktop::free_space(&t.dir);
            if let Some(free) = free.filter(|f| *f < plan.disk_bytes.saturating_add(SPARE_SPACE)) {
                let gb = |n: u64| n as f64 / (1u64 << 30) as f64;
                return Err(ugl_updater::Error::Io(format!(
                    "not enough space: the update needs {:.1} GB free while it installs, and the drive has {:.1} GB",
                    gb(plan.disk_bytes.saturating_add(SPARE_SPACE)),
                    gb(free)
                )));
            }
            self.change(app, source_id, |v| {
                v.phase = Phase::Downloading;
                v.version = Some(plan.to.clone());
                v.total = plan.download_bytes;
            });
            self.download(app, source_id, &http, t, &plan, progress).await?;
            Some(plan)
        };
        while let Err(e) = ready(&t.dir).await {
            if e != ugl_updater::Error::GameRunning {
                return Err(e);
            }
            self.change(app, source_id, |v| v.phase = Phase::WaitingForGame);
            for _ in 0..5 {
                tokio::time::sleep(TICK).await;
                if progress.stopped() {
                    return Err(ugl_updater::Error::Stopped);
                }
            }
        }
        self.change(app, source_id, |v| v.phase = Phase::Installing);
        let dir = t.dir.clone();
        tokio::task::spawn_blocking(move || ugl_updater::install(&dir, plan.as_deref()))
            .await
            .map_err(|e| ugl_updater::Error::Io(e.to_string()))?
    }

    async fn download(
        &self,
        app: &AppHandle,
        source_id: i64,
        http: &reqwest::Client,
        t: &Target,
        plan: &Plan,
        progress: &Progress,
    ) -> ugl_updater::Result<()> {
        let work = ugl_updater::download(http, &t.dir, plan, progress);
        tokio::pin!(work);
        let mut tick = tokio::time::interval(TICK);
        let mut speed = Speed::default();
        loop {
            tokio::select! {
                result = &mut work => return result,
                _ = tick.tick() => {
                    let (done, total) = progress.bytes();
                    let rate = speed.add(done);
                    self.change(app, source_id, |v| (v.downloaded, v.total, v.speed) = (done, total, rate));
                }
            }
        }
    }

    /// Stop the download; what is there is kept for resuming.
    pub fn pause(&self, source_id: i64) {
        if let Some(job) = self.jobs.lock().expect("update jobs").get(&source_id) {
            job.progress.stop();
        }
    }

    /// Delete a paused or failed update's downloaded data.
    pub async fn discard(&self, app: &AppHandle, source_id: i64) -> Result<(), Error> {
        if self.phase(source_id).is_some_and(Phase::running) {
            return Err(Error::Unsupported("pause the update first".into()));
        }
        let t = target(app, source_id).await?;
        tokio::task::spawn_blocking(move || ugl_updater::discard(&t.dir))
            .await
            .map_err(|e| Error::Task(e.to_string()))?
            .map_err(failed)?;
        self.jobs.lock().expect("update jobs").remove(&source_id);
        self.emit(app);
        Ok(())
    }
}

async fn ready(dir: &Path) -> ugl_updater::Result<()> {
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || ugl_updater::check_ready(&dir))
        .await
        .map_err(|e| ugl_updater::Error::Io(e.to_string()))?
}

/// Download speed over the last few ticks.
#[derive(Default)]
struct Speed(std::collections::VecDeque<u64>);

impl Speed {
    fn add(&mut self, done: u64) -> u64 {
        self.0.push_back(done);
        if self.0.len() > 6 {
            self.0.pop_front();
        }
        let ticks = (self.0.len() - 1) as u64;
        // Resuming counts existing data in a burst; never report below zero.
        done.saturating_sub(self.0[0]).checked_div(ticks * TICK.as_secs()).unwrap_or(0)
    }
}

// ---------- commands ----------

type CmdResult<T> = Result<T, Error>;

#[tauri::command]
pub fn update_jobs(state: tauri::State<'_, AppState>) -> Vec<JobView> {
    state.update_jobs.list()
}

#[tauri::command]
pub async fn source_update_plan(app: AppHandle, source_id: i64) -> CmdResult<PlanView> {
    let jobs = Arc::clone(&app.state::<AppState>().update_jobs);
    jobs.plan(&app, source_id).await
}

#[tauri::command]
pub async fn source_update_start(app: AppHandle, source_id: i64) -> CmdResult<()> {
    let jobs = Arc::clone(&app.state::<AppState>().update_jobs);
    jobs.start(&app, source_id).await
}

#[tauri::command]
pub fn source_update_pause(state: tauri::State<'_, AppState>, source_id: i64) {
    state.update_jobs.pause(source_id);
}

#[tauri::command]
pub async fn source_update_discard(app: AppHandle, source_id: i64) -> CmdResult<()> {
    let jobs = Arc::clone(&app.state::<AppState>().update_jobs);
    jobs.discard(&app, source_id).await
}

#[cfg(test)]
mod tests {
    use super::Speed;

    #[test]
    fn speed_is_an_average_and_never_negative() {
        let mut s = Speed::default();
        assert_eq!(s.add(0), 0);
        assert_eq!(s.add(100), 100);
        assert_eq!(s.add(400), 200);
        assert_eq!(s.add(0), 0);
    }
}
