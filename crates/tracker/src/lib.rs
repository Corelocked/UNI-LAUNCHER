//! Local playtime tracker.
//!
//! A single background thread wakes every few seconds, takes one process
//! snapshot, maps processes to library sources ([`matcher`]), and turns that
//! into sessions with active/idle time ([`session`]). It sleeps on a channel
//! between ticks, so it costs nothing in between, and it skips the snapshot
//! entirely when there is nothing to watch.
//!
//! Detection works for games started from anywhere (this app, the store
//! client, a desktop shortcut), including launcher-spawned processes, packaged
//! apps and Minecraft JVMs. It only looks at process names, paths and JVM
//! arguments, never at game memory, so it is safe alongside kernel anti-cheat.

mod input;
mod matcher;
mod procs;
mod session;

pub use procs::SUPPORTED;
pub use session::{CONFIRM_SECS, GRACE_SECS};
pub use ugl_core::library::TrackTarget;

use std::collections::HashSet;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackerEvent {
    /// Running long enough to count; `started_at` is when it was first seen.
    Started {
        source_id: i64,
        started_at: i64,
    },
    /// Periodic checkpoint of an open session.
    Progress {
        source_id: i64,
        started_at: i64,
        at: i64,
        active_secs: i64,
        idle_secs: i64,
    },
    Ended {
        source_id: i64,
        started_at: i64,
        ended_at: i64,
        active_secs: i64,
        idle_secs: i64,
    },
}

enum Cmd {
    Targets(Vec<TrackTarget>),
    IdleThreshold(Option<i64>),
    Enabled(bool),
    /// A game was just launched from the app: poll faster for a while.
    ExpectLaunch,
    Shutdown(mpsc::Sender<Vec<TrackerEvent>>),
}

const TICK: Duration = Duration::from_secs(5);
const FAST_TICK: Duration = Duration::from_secs(2);
const FAST_WINDOW: Duration = Duration::from_secs(90);

pub struct Tracker {
    tx: mpsc::Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

impl Tracker {
    /// Start the tracker thread. `on_event` runs on that thread; keep it quick
    /// (e.g. forward into a channel).
    pub fn spawn(on_event: impl FnMut(TrackerEvent) + Send + 'static) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new().name("ugl-tracker".into()).spawn(move || run(rx, on_event))?;
        Ok(Self { tx, thread: Some(thread) })
    }

    pub fn set_targets(&self, targets: Vec<TrackTarget>) {
        let _ = self.tx.send(Cmd::Targets(targets));
    }

    /// `None` disables AFK detection (all time counts as active).
    pub fn set_idle_threshold(&self, secs: Option<u64>) {
        let _ = self.tx.send(Cmd::IdleThreshold(secs.map(|s| s as i64)));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.tx.send(Cmd::Enabled(enabled));
    }

    pub fn expect_launch(&self) {
        let _ = self.tx.send(Cmd::ExpectLaunch);
    }

    /// Stop the thread and return the sessions it closed, so the caller can
    /// persist them before the process exits.
    pub fn shutdown(mut self) -> Vec<TrackerEvent> {
        let (reply_tx, reply_rx) = mpsc::channel();
        let ended = if self.tx.send(Cmd::Shutdown(reply_tx)).is_ok() {
            reply_rx.recv_timeout(Duration::from_secs(3)).unwrap_or_default()
        } else {
            Vec::new()
        };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        ended
    }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn run(rx: mpsc::Receiver<Cmd>, mut on_event: impl FnMut(TrackerEvent)) {
    let mut table = procs::ProcessTable::default();
    let mut input = input::InputMonitor::default();
    let mut sessions = session::Sessions::default();
    sessions.threshold = Some(300);
    let mut matcher = matcher::Matcher::default();
    let mut enabled = true;
    let mut fast_until: Option<Instant> = None;
    let mut next_tick = Instant::now();
    let mut events = Vec::new();

    loop {
        let wait = next_tick.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(Cmd::Targets(t)) => matcher = matcher::Matcher::new(&t),
            Ok(Cmd::IdleThreshold(t)) => sessions.threshold = t.filter(|s| *s > 0),
            Ok(Cmd::Enabled(on)) => {
                enabled = on;
                if !on {
                    sessions.end_all(input.last_input_at(unix_now()), &mut events);
                }
            }
            Ok(Cmd::ExpectLaunch) => {
                fast_until = Some(Instant::now() + FAST_WINDOW);
                next_tick = Instant::now() + FAST_TICK;
            }
            Ok(Cmd::Shutdown(reply)) => {
                let mut ended = Vec::new();
                sessions.end_all(input.last_input_at(unix_now()), &mut ended);
                let _ = reply.send(ended);
                return;
            }
            Err(RecvTimeoutError::Timeout) => {
                let now = unix_now();
                if enabled && !(matcher.is_empty() && sessions.is_empty()) {
                    let running: HashSet<i64> = table.refresh().filter_map(|p| matcher.source_for(p)).collect();
                    let last_input =
                        if running.is_empty() && sessions.is_empty() { None } else { input.last_input_at(now) };
                    sessions.tick(now, &running, last_input, &mut events);
                }
                let fast = fast_until.is_some_and(|t| Instant::now() < t);
                next_tick = Instant::now() + if fast { FAST_TICK } else { TICK };
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
        for e in events.drain(..) {
            on_event(e);
        }
    }
}
