//! Playtime analytics for the dashboard.
//!
//! Two kinds of numbers, labelled as such in the UI:
//! * **All time** combines platform-reported totals with local sessions
//!   (reconciled, see `sessions.rs`).
//! * **Periods** (last 7/30/365 days) and the activity heatmap can only use
//!   sessions recorded by this app, because platforms report totals without dates.

use super::Library;
use super::sessions::session_totals;
use crate::util::unix_now;
use crate::{PlatformId, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const DAY: i64 = 86_400;
/// Days shown in the heatmap: 53 full weeks.
pub const HEATMAP_DAYS: i64 = 371;
/// A day counts toward a streak with at least this much active play.
const STREAK_MIN_SECS: i64 = 60;

#[derive(Debug, Clone, Serialize)]
pub struct Stats {
    /// `None` = all time.
    pub range_days: Option<u32>,
    /// All-time playtime across the library (platform-reported + tracked).
    pub total_secs: i64,
    /// Active play recorded in the period.
    pub tracked_secs: i64,
    pub idle_secs: i64,
    pub sessions: i64,
    pub games_played: i64,
    pub current_streak: u32,
    pub longest_streak: u32,
    /// Tracked active seconds per local day, oldest first, ending today.
    pub daily: Vec<DayTotal>,
    pub by_platform: Vec<PlatformTotal>,
    pub top_games: Vec<GameTotal>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DayTotal {
    /// `YYYY-MM-DD` in the user's local time.
    pub day: String,
    pub secs: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlatformTotal {
    pub platform: PlatformId,
    pub secs: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct GameTotal {
    pub game_id: i64,
    pub title: String,
    pub secs: i64,
    pub sessions: i64,
}

struct Row {
    game_id: i64,
    platform: PlatformId,
    start: i64,
    end: i64,
    active: i64,
    idle: i64,
}

impl Library {
    /// `tz_offset_secs` is the local UTC offset (east positive), used to cut days.
    pub async fn stats(&self, range_days: Option<u32>, tz_offset_secs: i64, top: usize) -> Result<Stats> {
        self.with_db(move |conn| {
            let now = unix_now();
            let today = local_day(now, tz_offset_secs);

            let mut titles: HashMap<i64, String> = HashMap::new();
            let mut stmt = conn.prepare("SELECT id, title FROM games")?;
            for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
                let (id, title) = row?;
                titles.insert(id, title);
            }

            let mut sessions = Vec::new();
            let mut stmt = conn.prepare(
                "SELECT src.game_id, src.platform, s.started_at, s.ended_at, s.active_secs, s.idle_secs
                 FROM sessions s JOIN game_sources src ON src.id = s.source_id",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                sessions.push(Row {
                    game_id: r.get(0)?,
                    platform: r.get::<_, String>(1)?.parse()?,
                    start: r.get(2)?,
                    end: r.get(3)?,
                    active: r.get(4)?,
                    idle: r.get(5)?,
                });
            }

            // Daily buckets over all sessions (for streaks); the heatmap is a window of it.
            let mut per_day: BTreeMap<i64, f64> = BTreeMap::new();
            for s in &sessions {
                spread_over_days(s.start, s.end, s.active as f64, tz_offset_secs, &mut per_day);
            }
            let played_days: BTreeSet<i64> =
                per_day.iter().filter(|(_, secs)| **secs >= STREAK_MIN_SECS as f64).map(|(d, _)| *d).collect();
            let (current_streak, longest_streak) = streaks(&played_days, today);
            let daily = (today - HEATMAP_DAYS + 1..=today)
                .map(|d| DayTotal { day: ymd(d), secs: per_day.get(&d).copied().unwrap_or(0.0).round() as i64 })
                .collect();

            // All-time library total: platform totals + unreported local time.
            let totals = session_totals(conn)?;
            let mut stmt =
                conn.prepare("SELECT id, game_id, platform, COALESCE(playtime_secs, 0) FROM game_sources")?;
            let mut all_time_game: HashMap<i64, i64> = HashMap::new();
            let mut all_time_platform: HashMap<PlatformId, i64> = HashMap::new();
            let mut sessions_per_game: HashMap<i64, i64> = HashMap::new();
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let source_id: i64 = r.get(0)?;
                let game_id: i64 = r.get(1)?;
                let platform: PlatformId = r.get::<_, String>(2)?.parse()?;
                let t = totals.get(&source_id).copied().unwrap_or_default();
                let secs = r.get::<_, i64>(3)? + t.unreported;
                if secs > 0 {
                    *all_time_game.entry(game_id).or_default() += secs;
                    *all_time_platform.entry(platform).or_default() += secs;
                }
                *sessions_per_game.entry(game_id).or_default() += t.count;
            }
            let total_secs = all_time_game.values().sum();

            let (tracked_secs, idle_secs, session_count, game_secs, platform_secs, sessions_by_game) = match range_days
            {
                None => {
                    let tracked = sessions.iter().map(|s| s.active).sum();
                    let idle = sessions.iter().map(|s| s.idle).sum();
                    (tracked, idle, sessions.len() as i64, all_time_game, all_time_platform, sessions_per_game)
                }
                Some(days) => {
                    let from = day_start(today - days as i64 + 1, tz_offset_secs);
                    let mut games: HashMap<i64, i64> = HashMap::new();
                    let mut platforms: HashMap<PlatformId, i64> = HashMap::new();
                    let mut counts: HashMap<i64, i64> = HashMap::new();
                    let (mut tracked, mut idle, mut count) = (0.0, 0.0, 0);
                    for s in sessions.iter().filter(|s| s.end > from) {
                        let frac = overlap_fraction(s.start, s.end, from, i64::MAX);
                        let active = s.active as f64 * frac;
                        tracked += active;
                        idle += s.idle as f64 * frac;
                        count += 1;
                        *games.entry(s.game_id).or_default() += active.round() as i64;
                        *platforms.entry(s.platform).or_default() += active.round() as i64;
                        *counts.entry(s.game_id).or_default() += 1;
                    }
                    (tracked.round() as i64, idle.round() as i64, count, games, platforms, counts)
                }
            };

            let mut top_games: Vec<GameTotal> = game_secs
                .iter()
                .filter(|(_, secs)| **secs > 0)
                .map(|(id, secs)| GameTotal {
                    game_id: *id,
                    title: titles.get(id).cloned().unwrap_or_default(),
                    secs: *secs,
                    sessions: sessions_by_game.get(id).copied().unwrap_or(0),
                })
                .collect();
            top_games.sort_by(|a, b| b.secs.cmp(&a.secs).then_with(|| a.title.cmp(&b.title)));
            let games_played = top_games.len() as i64;
            top_games.truncate(top);

            let mut by_platform: Vec<PlatformTotal> = platform_secs
                .into_iter()
                .filter(|(_, secs)| *secs > 0)
                .map(|(platform, secs)| PlatformTotal { platform, secs })
                .collect();
            by_platform.sort_by_key(|p| std::cmp::Reverse(p.secs));

            Ok(Stats {
                range_days,
                total_secs,
                tracked_secs,
                idle_secs,
                sessions: session_count,
                games_played,
                current_streak,
                longest_streak,
                daily,
                by_platform,
                top_games,
            })
        })
        .await
    }
}

fn local_day(t: i64, tz: i64) -> i64 {
    (t + tz).div_euclid(DAY)
}

fn day_start(day: i64, tz: i64) -> i64 {
    day * DAY - tz
}

/// Fraction of `[start, end]` inside `[from, to)`; zero-length sessions count fully if inside.
fn overlap_fraction(start: i64, end: i64, from: i64, to: i64) -> f64 {
    if end <= start {
        return if start >= from && start < to { 1.0 } else { 0.0 };
    }
    let overlap = end.min(to) - start.max(from);
    (overlap.max(0) as f64) / ((end - start) as f64)
}

/// Spread `amount` across local days in proportion to wall-clock overlap
/// (a session from 23:00 to 01:00 credits both days).
fn spread_over_days(start: i64, end: i64, amount: f64, tz: i64, out: &mut BTreeMap<i64, f64>) {
    let (first, last) = (local_day(start, tz), local_day(end.max(start), tz));
    for day in first..=last {
        let frac = overlap_fraction(start, end, day_start(day, tz), day_start(day + 1, tz));
        if frac > 0.0 {
            *out.entry(day).or_default() += amount * frac;
        }
    }
}

/// (current, longest). The current streak may end yesterday: today isn't over.
fn streaks(days: &BTreeSet<i64>, today: i64) -> (u32, u32) {
    let mut longest = 0u32;
    let mut run = 0u32;
    let mut prev: Option<i64> = None;
    for &d in days {
        run = if prev == Some(d - 1) { run + 1 } else { 1 };
        longest = longest.max(run);
        prev = Some(d);
    }
    let mut current = 0u32;
    let mut d = if days.contains(&today) { today } else { today - 1 };
    while days.contains(&d) {
        current += 1;
        d -= 1;
    }
    (current, longest)
}

/// Days since 1970-01-01 to `YYYY-MM-DD` (proleptic Gregorian; H. Hinnant's algorithm).
fn ymd(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(ymd(0), "1970-01-01");
        assert_eq!(ymd(19_782), "2024-02-29");
        assert_eq!(ymd(-1), "1969-12-31");
    }

    #[test]
    fn sessions_split_across_midnight() {
        let mut out = BTreeMap::new();
        // 23:00 -> 01:00 UTC on day 10/11, 7200s active.
        spread_over_days(10 * DAY + 23 * 3600, 11 * DAY + 3600, 7200.0, 0, &mut out);
        assert_eq!(out.get(&10).copied(), Some(3600.0));
        assert_eq!(out.get(&11).copied(), Some(3600.0));
        // Same session seen from UTC+2 falls entirely on local day 11.
        let mut out = BTreeMap::new();
        spread_over_days(10 * DAY + 23 * 3600, 11 * DAY + 3600, 7200.0, 7200, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out.get(&11).copied(), Some(7200.0));
    }

    #[test]
    fn streak_counting() {
        let days: BTreeSet<i64> = [1, 2, 3, 7, 8, 9, 10].into_iter().collect();
        assert_eq!(streaks(&days, 10), (4, 4));
        assert_eq!(streaks(&days, 11), (4, 4)); // today not played yet
        assert_eq!(streaks(&days, 12), (0, 4));
    }
}
