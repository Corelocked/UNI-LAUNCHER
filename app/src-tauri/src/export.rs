//! Session export (CSV / JSON) for the analytics dashboard.

use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use ugl_core::PlatformId;
use ugl_core::library::SessionView;

#[derive(Serialize)]
struct Row<'a> {
    id: i64,
    game: &'a str,
    platform: PlatformId,
    started_at: String,
    ended_at: String,
    started_unix: i64,
    ended_unix: i64,
    active_secs: i64,
    idle_secs: i64,
}

fn rfc3339(t: i64) -> String {
    OffsetDateTime::from_unix_timestamp(t).ok().and_then(|d| d.format(&Rfc3339).ok()).unwrap_or_default()
}

fn rows(sessions: &[SessionView]) -> impl Iterator<Item = Row<'_>> {
    sessions.iter().map(|s| Row {
        id: s.id,
        game: &s.title,
        platform: s.platform,
        started_at: rfc3339(s.started_at),
        ended_at: rfc3339(s.ended_at),
        started_unix: s.started_at,
        ended_unix: s.ended_at,
        active_secs: s.active_secs,
        idle_secs: s.idle_secs,
    })
}

pub fn json(sessions: &[SessionView]) -> Result<String, ugl_core::Error> {
    Ok(serde_json::to_string_pretty(&rows(sessions).collect::<Vec<_>>())?)
}

/// RFC 4180 CSV. Cells that a spreadsheet would treat as formulas are
/// prefixed with a quote (CSV injection guard; game titles are user data).
pub fn csv(sessions: &[SessionView]) -> String {
    fn cell(v: &str) -> String {
        let v = if v.starts_with(['=', '+', '-', '@']) { format!("'{v}") } else { v.to_string() };
        if v.contains([',', '"', '\n', '\r']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v }
    }
    let mut out = String::from("id,game,platform,started_at,ended_at,active_secs,idle_secs\r\n");
    for r in rows(sessions) {
        out.push_str(&format!(
            "{},{},{},{},{},{},{}\r\n",
            r.id,
            cell(r.game),
            r.platform.as_str(),
            r.started_at,
            r.ended_at,
            r.active_secs,
            r.idle_secs
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_escapes_and_guards() {
        let s = |title: &str| SessionView {
            id: 1,
            game_id: 1,
            source_id: 1,
            title: title.into(),
            platform: PlatformId::Steam,
            started_at: 0,
            ended_at: 60,
            active_secs: 60,
            idle_secs: 0,
            open: false,
        };
        let out = csv(&[s("Hello, \"World\""), s("=HYPERLINK(1)")]);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[1], r#"1,"Hello, ""World""",steam,1970-01-01T00:00:00Z,1970-01-01T00:01:00Z,60,0"#);
        assert!(lines[2].contains(",'=HYPERLINK(1),"));
    }
}
