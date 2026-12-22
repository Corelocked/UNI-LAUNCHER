//! Discord Rich Presence, ToS-compliant.
//!
//! Talks to the user's running Discord client over its local IPC socket with
//! the user's own Discord *application* ID (created in the Developer Portal,
//! public, not a secret). No user tokens, no self-botting, no reading of
//! friends or messages: presence goes out, nothing comes in.
//!
//! A background thread owns the connection. It connects only while there is
//! an activity to show, retries every 15 s while Discord is closed, and
//! disconnects (which clears the presence) when the game ends.

mod ipc;

use serde::Serialize;
use serde_json::{Value, json};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RETRY: Duration = Duration::from_secs(15);
const KEEPALIVE: Duration = Duration::from_secs(60);

/// What to show. Text fields are trimmed to Discord's 128-character limit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Activity {
    /// First line, e.g. the game title.
    pub details: Option<String>,
    /// Second line, e.g. "on Steam".
    pub state: Option<String>,
    /// Unix seconds; Discord shows an elapsed timer from here.
    pub start: Option<i64>,
    /// Asset key or https image URL.
    pub large_image: Option<String>,
    pub large_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    /// No application ID configured.
    Off,
    /// Configured, nothing to show right now.
    Idle,
    /// Showing an activity; `user` is the Discord username when known.
    Connected { user: Option<String> },
    /// Something is wrong (Discord closed, bad application ID...); retried.
    Error { message: String },
}

enum Cmd {
    Configure(Option<String>),
    Set(Option<Activity>),
}

pub struct Presence {
    tx: mpsc::Sender<Cmd>,
    status: Arc<Mutex<Status>>,
}

impl Presence {
    pub fn spawn() -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::Off));
        let st = Arc::clone(&status);
        std::thread::Builder::new().name("ugl-discord".into()).spawn(move || Worker::new(st).run(rx))?;
        Ok(Self { tx, status })
    }

    /// Set (or clear) the Discord application ID. Must be a numeric snowflake.
    pub fn configure(&self, client_id: Option<String>) {
        let _ = self.tx.send(Cmd::Configure(client_id.filter(|id| valid_client_id(id))));
    }

    pub fn set(&self, activity: Option<Activity>) {
        let _ = self.tx.send(Cmd::Set(activity));
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or(Status::Off)
    }
}

pub fn valid_client_id(id: &str) -> bool {
    (17..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

struct Worker {
    status: Arc<Mutex<Status>>,
    client_id: Option<String>,
    desired: Option<Activity>,
    /// What Discord currently shows through our connection (`None` = nothing / not connected).
    shown: Option<Activity>,
    conn: Option<Box<dyn ipc::Stream>>,
    user: Option<String>,
    /// Newer field that shows `details` as the member-list status line; dropped
    /// automatically if this Discord build rejects it.
    status_display: bool,
    nonce: u64,
}

impl Worker {
    fn new(status: Arc<Mutex<Status>>) -> Self {
        Self {
            status,
            client_id: None,
            desired: None,
            shown: None,
            conn: None,
            user: None,
            status_display: true,
            nonce: 0,
        }
    }

    fn run(mut self, rx: mpsc::Receiver<Cmd>) {
        loop {
            let configured = self.client_id.is_some();
            let msg = if configured && self.desired != self.shown {
                rx.recv_timeout(RETRY)
            } else if configured && self.shown.is_some() {
                // Re-send periodically so a restarted Discord gets the presence back.
                rx.recv_timeout(KEEPALIVE)
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match msg {
                Ok(Cmd::Configure(id)) => {
                    if id != self.client_id {
                        self.disconnect();
                        self.client_id = id;
                    }
                }
                Ok(Cmd::Set(a)) => self.desired = a,
                Err(RecvTimeoutError::Timeout) => {
                    if self.desired == self.shown {
                        self.shown = None; // force a refresh; a dead pipe reconnects
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.sync();
        }
    }

    fn set_status(&self, s: Status) {
        if let Ok(mut g) = self.status.lock() {
            *g = s;
        }
    }

    fn disconnect(&mut self) {
        // Closing the socket makes Discord clear our activity.
        self.conn = None;
        self.shown = None;
    }

    fn sync(&mut self) {
        let Some(client_id) = self.client_id.clone() else {
            self.disconnect();
            self.set_status(Status::Off);
            return;
        };
        if self.desired == self.shown {
            return;
        }
        let Some(activity) = self.desired.clone() else {
            self.disconnect();
            self.set_status(Status::Idle);
            return;
        };
        if let Err(e) = self.show(&client_id, &activity) {
            tracing::debug!("discord presence: {e}");
            self.disconnect();
            self.set_status(Status::Error { message: e });
        }
    }

    fn show(&mut self, client_id: &str, activity: &Activity) -> Result<(), String> {
        if self.conn.is_none() {
            let mut s = ipc::connect().map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => "Discord is not running".to_string(),
                _ => format!("could not reach Discord: {e}"),
            })?;
            ipc::write_frame(s.as_mut(), ipc::OP_HANDSHAKE, &json!({ "v": 1, "client_id": client_id }))
                .map_err(|e| e.to_string())?;
            let (op, ready) = ipc::read_frame(s.as_mut()).map_err(|e| e.to_string())?;
            if op == ipc::OP_CLOSE || ready["evt"] != "READY" {
                let msg = ready["message"].as_str().unwrap_or("handshake rejected");
                return Err(format!("Discord refused the connection ({msg}). Check the application ID."));
            }
            self.user = ready["data"]["user"]["username"].as_str().map(str::to_string);
            self.conn = Some(s);
        }
        let reply = self.send_activity(activity)?;
        if reply["evt"] == "ERROR" && self.status_display {
            // Older clients may reject the newer field: retry without it.
            self.status_display = false;
            let reply = self.send_activity(activity)?;
            check(&reply)?;
        } else {
            check(&reply)?;
        }
        self.shown = Some(activity.clone());
        self.set_status(Status::Connected { user: self.user.clone() });
        Ok(())
    }

    fn send_activity(&mut self, activity: &Activity) -> Result<Value, String> {
        self.nonce += 1;
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity_json(activity, self.status_display) },
            "nonce": format!("ugl-{}", self.nonce),
        });
        let conn = self.conn.as_mut().ok_or("not connected")?;
        ipc::write_frame(conn.as_mut(), ipc::OP_FRAME, &payload).map_err(|e| e.to_string())?;
        // Skip unrelated dispatches until our command's reply arrives.
        for _ in 0..8 {
            let (op, reply) = ipc::read_frame(conn.as_mut()).map_err(|e| e.to_string())?;
            if op == ipc::OP_CLOSE {
                return Err(reply["message"].as_str().unwrap_or("Discord closed the connection").to_string());
            }
            if reply["cmd"] == "SET_ACTIVITY" {
                return Ok(reply);
            }
        }
        Err("no reply from Discord".into())
    }
}

fn check(reply: &Value) -> Result<(), String> {
    if reply["evt"] == "ERROR" {
        return Err(reply["data"]["message"].as_str().unwrap_or("Discord rejected the presence update").to_string());
    }
    Ok(())
}

/// Discord requires 2–128 characters per text field.
fn text(s: &Option<String>) -> Option<String> {
    let s = s.as_deref()?.trim();
    if s.chars().count() < 2 {
        return None;
    }
    Some(s.chars().take(128).collect())
}

fn activity_json(a: &Activity, status_display: bool) -> Value {
    let mut v = json!({ "type": 0, "instance": false });
    if let Some(d) = text(&a.details) {
        v["details"] = d.into();
        if status_display {
            // 2 = show `details` in the member list ("Playing <details>").
            v["status_display_type"] = 2.into();
        }
    }
    if let Some(s) = text(&a.state) {
        v["state"] = s.into();
    }
    if let Some(start) = a.start {
        v["timestamps"] = json!({ "start": start });
    }
    let mut assets = serde_json::Map::new();
    if let Some(img) = a.large_image.as_deref().filter(|u| u.len() <= 256) {
        assets.insert("large_image".into(), img.into());
        if let Some(t) = text(&a.large_text) {
            assets.insert("large_text".into(), t.into());
        }
    }
    if !assets.is_empty() {
        v["assets"] = Value::Object(assets);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_activity_payload() {
        let a = Activity {
            details: Some("Hades".into()),
            state: Some("on Steam".into()),
            start: Some(1_700_000_000),
            large_image: Some("https://cdn.example/hades.jpg".into()),
            large_text: Some("Hades".into()),
        };
        let v = activity_json(&a, true);
        assert_eq!(v["details"], "Hades");
        assert_eq!(v["status_display_type"], 2);
        assert_eq!(v["timestamps"]["start"], 1_700_000_000);
        assert_eq!(v["assets"]["large_image"], "https://cdn.example/hades.jpg");
        let plain = activity_json(&Activity { details: Some("X".into()), ..Default::default() }, false);
        assert!(plain.get("details").is_none(), "too-short text is omitted, not rejected");
        assert!(plain.get("status_display_type").is_none() && plain.get("assets").is_none());
    }

    #[test]
    fn client_ids_are_snowflakes() {
        assert!(valid_client_id("1234567890123456789"));
        assert!(!valid_client_id("abc"));
        assert!(!valid_client_id("12345"));
    }
}
