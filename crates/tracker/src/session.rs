//! Session accounting: turns "which sources are running now" plus "when was
//! the last user input" into sessions with active and idle time. Pure logic
//! with an injected clock, so it is fully unit tested.

use crate::TrackerEvent;
use std::collections::{HashMap, HashSet};

/// Seen running this long before a session is reported (skips launchers that flash by).
pub const CONFIRM_SECS: i64 = 10;
/// Gone this long before a session ends (bridges launcher → game hand-offs and restarts).
pub const GRACE_SECS: i64 = 15;
/// Checkpoint interval for open sessions.
pub const FLUSH_SECS: i64 = 30;
/// A pause between ticks longer than this means the machine slept; that time is not counted.
pub const SLEEP_GAP_SECS: i64 = 90;

#[derive(Debug, Clone)]
struct Live {
    first_seen: i64,
    last_seen: i64,
    confirmed: bool,
    /// Time up to which active/idle has been classified.
    acc: i64,
    active: i64,
    idle: i64,
    last_flush: i64,
}

impl Live {
    /// Classify `[acc, until)`. Time up to the last input is active; time after
    /// it stays pending until either new input arrives (→ active) or the idle
    /// threshold is crossed (→ the whole stretch since the last input is idle).
    fn account(&mut self, until: i64, last_input: Option<i64>, threshold: Option<i64>) {
        if until <= self.acc {
            return;
        }
        let (Some(th), Some(input)) = (threshold, last_input) else {
            self.active += until - self.acc;
            self.acc = until;
            return;
        };
        let input = input.min(until);
        if input > self.acc {
            self.active += input - self.acc;
            self.acc = input;
        }
        if until - input >= th {
            self.idle += until - self.acc;
            self.acc = until;
        }
    }

    /// Close at `end`: pending time shorter than the threshold counts as active.
    fn finish(&mut self, end: i64, last_input: Option<i64>, threshold: Option<i64>) {
        self.account(end, last_input, threshold);
        if self.acc < end {
            self.active += end - self.acc;
            self.acc = end;
        }
    }
}

#[derive(Default)]
pub struct Sessions {
    live: HashMap<i64, Live>,
    /// Idle threshold in seconds; `None` = count everything as active.
    pub threshold: Option<i64>,
    last_tick: Option<i64>,
}

impl Sessions {
    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    pub fn tick(&mut self, now: i64, running: &HashSet<i64>, last_input: Option<i64>, out: &mut Vec<TrackerEvent>) {
        let slept = self.last_tick.is_some_and(|t| now - t > SLEEP_GAP_SECS);
        self.last_tick = Some(now);
        if slept {
            for l in self.live.values_mut() {
                l.acc = now.max(l.acc);
            }
        }

        for &id in running {
            self.live
                .entry(id)
                .or_insert(Live {
                    first_seen: now,
                    last_seen: now,
                    confirmed: false,
                    acc: now,
                    active: 0,
                    idle: 0,
                    last_flush: now,
                })
                .last_seen = now;
        }

        let threshold = self.threshold;
        let mut ended = Vec::new();
        for (&id, l) in self.live.iter_mut() {
            let is_running = running.contains(&id);
            if is_running {
                l.account(now, last_input, threshold);
                if !l.confirmed && now - l.first_seen >= CONFIRM_SECS {
                    l.confirmed = true;
                    l.last_flush = now;
                    out.push(TrackerEvent::Started { source_id: id, started_at: l.first_seen });
                } else if l.confirmed && now - l.last_flush >= FLUSH_SECS {
                    l.last_flush = now;
                    out.push(TrackerEvent::Progress {
                        source_id: id,
                        started_at: l.first_seen,
                        at: now,
                        active_secs: l.active,
                        idle_secs: l.idle,
                    });
                }
            } else if now - l.last_seen >= GRACE_SECS || slept {
                ended.push(id);
            }
        }
        for id in ended {
            self.end(id, last_input, out);
        }
    }

    /// End every session now (tracking disabled or app exiting).
    pub fn end_all(&mut self, last_input: Option<i64>, out: &mut Vec<TrackerEvent>) {
        let ids: Vec<i64> = self.live.keys().copied().collect();
        for id in ids {
            self.end(id, last_input, out);
        }
    }

    fn end(&mut self, id: i64, last_input: Option<i64>, out: &mut Vec<TrackerEvent>) {
        let Some(mut l) = self.live.remove(&id) else {
            return;
        };
        if !l.confirmed {
            return;
        }
        l.finish(l.last_seen, last_input, self.threshold);
        out.push(TrackerEvent::Ended {
            source_id: id,
            started_at: l.first_seen,
            ended_at: l.last_seen,
            active_secs: l.active,
            idle_secs: l.idle,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[i64]) -> HashSet<i64> {
        ids.iter().copied().collect()
    }

    /// Drive a session second by second-ish (5 s ticks) with an input timeline.
    fn run(
        s: &mut Sessions,
        from: i64,
        to: i64,
        running: &[i64],
        input: impl Fn(i64) -> Option<i64>,
    ) -> Vec<TrackerEvent> {
        let mut out = Vec::new();
        let mut t = from;
        while t <= to {
            s.tick(t, &set(running), input(t), &mut out);
            t += 5;
        }
        out
    }

    #[test]
    fn confirms_checkpoints_and_ends_after_grace() {
        let mut s = Sessions::default();
        let ev = run(&mut s, 0, 120, &[7], Some);
        assert!(matches!(ev[0], TrackerEvent::Started { source_id: 7, started_at: 0 }));
        assert!(ev.iter().any(|e| matches!(e, TrackerEvent::Progress { .. })));
        // Process gone at 125: still live within grace, ended at 140.
        let ev = run(&mut s, 125, 140, &[], |_| Some(120));
        let TrackerEvent::Ended { ended_at, active_secs, idle_secs, .. } = ev.last().unwrap().clone() else { panic!() };
        assert_eq!((ended_at, active_secs, idle_secs), (120, 120, 0));
    }

    #[test]
    fn launchers_that_flash_by_are_ignored() {
        let mut s = Sessions::default();
        let mut ev = run(&mut s, 0, 5, &[1], Some);
        ev.extend(run(&mut s, 10, 40, &[], Some));
        assert!(ev.is_empty());
    }

    #[test]
    fn afk_time_is_idle_once_threshold_passes() {
        let mut s = Sessions { threshold: Some(300), ..Default::default() };
        // Input until t=600, then nothing until exit at t=1500.
        let input = |t: i64| Some(t.min(600));
        let mut ev = run(&mut s, 0, 1500, &[3], input);
        ev.extend(run(&mut s, 1505, 1530, &[], input));
        let TrackerEvent::Ended { active_secs, idle_secs, .. } = ev.last().unwrap().clone() else { panic!() };
        assert_eq!((active_secs, idle_secs), (600, 900));
    }

    #[test]
    fn short_pauses_stay_active() {
        let mut s = Sessions { threshold: Some(300), ..Default::default() };
        // A 4-minute pause (below the 5-minute threshold) between inputs.
        let input = |t: i64| Some(if (100..340).contains(&t) { 100 } else { t });
        let mut ev = run(&mut s, 0, 600, &[3], input);
        ev.extend(run(&mut s, 605, 630, &[], input));
        let TrackerEvent::Ended { active_secs, idle_secs, .. } = ev.last().unwrap().clone() else { panic!() };
        assert_eq!((active_secs, idle_secs), (600, 0));
    }

    #[test]
    fn sleep_is_not_counted() {
        let mut s = Sessions::default();
        let mut ev = run(&mut s, 0, 100, &[3], Some);
        // Machine sleeps for an hour with the game open, then the game is closed.
        ev.extend(run(&mut s, 3700, 3700, &[3], Some));
        ev.extend(run(&mut s, 3705, 3730, &[], Some));
        let TrackerEvent::Ended { active_secs, .. } = ev.last().unwrap().clone() else { panic!() };
        assert_eq!(active_secs, 100);
    }
}
