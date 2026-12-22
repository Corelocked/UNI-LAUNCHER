//! Long-lived background services owned by the app.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter};
use ugl_artwork::ArtworkWorker;
use ugl_core::library::Library;

pub const EVENT_ARTWORK_UPDATED: &str = "artwork://updated";

/// Runs the artwork worker in the background. At most one run at a time;
/// requests that arrive during a run are coalesced into one follow-up run.
pub struct ArtworkService {
    worker: Arc<ArtworkWorker>,
    running: Arc<AtomicBool>,
    rerun: Arc<AtomicBool>,
}

impl ArtworkService {
    pub fn new(library: Arc<Library>, cache_dir: PathBuf) -> Self {
        Self {
            worker: Arc::new(ArtworkWorker::new(library, cache_dir)),
            running: Arc::new(AtomicBool::new(false)),
            rerun: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn kick(&self, app: &AppHandle) {
        if self.running.swap(true, Ordering::AcqRel) {
            self.rerun.store(true, Ordering::Release);
            return;
        }
        let (worker, running, rerun, app) =
            (Arc::clone(&self.worker), Arc::clone(&self.running), Arc::clone(&self.rerun), app.clone());
        tauri::async_runtime::spawn(async move {
            loop {
                let emitter = app.clone();
                let result = worker
                    .run(move |stored| {
                        if stored > 0 {
                            let _ = emitter.emit(EVENT_ARTWORK_UPDATED, stored);
                        }
                    })
                    .await;
                match result {
                    Ok(n) if n > 0 => tracing::info!("artwork: cached {n} image(s)"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!("artwork run failed: {e}"),
                }
                if !rerun.swap(false, Ordering::AcqRel) {
                    break;
                }
            }
            running.store(false, Ordering::Release);
        });
    }
}
