//! Discord's local RPC transport: a named pipe (Windows) or Unix socket,
//! carrying frames of `[opcode: u32 LE][length: u32 LE][JSON]`.
//!
//! This is the documented Rich Presence path used by the official Game SDK.
//! It needs only a public application (client) ID, no user token.

use serde_json::Value;
use std::io::{self, Read, Write};

pub const OP_HANDSHAKE: u32 = 0;
pub const OP_FRAME: u32 = 1;
pub const OP_CLOSE: u32 = 2;

const MAX_FRAME: u32 = 64 * 1024;

pub trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

pub fn encode(op: u32, payload: &Value) -> Vec<u8> {
    let body = payload.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

pub fn write_frame(s: &mut dyn Stream, op: u32, payload: &Value) -> io::Result<()> {
    s.write_all(&encode(op, payload))?;
    s.flush()
}

pub fn read_frame(s: &mut dyn Stream) -> io::Result<(u32, Value)> {
    let mut header = [0u8; 8];
    s.read_exact(&mut header)?;
    let op = u32::from_le_bytes(header[..4].try_into().expect("4 bytes"));
    let len = u32::from_le_bytes(header[4..].try_into().expect("4 bytes"));
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "oversized frame from Discord"));
    }
    let mut body = vec![0u8; len as usize];
    s.read_exact(&mut body)?;
    let value = serde_json::from_slice(&body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok((op, value))
}

/// Connect to the first Discord IPC endpoint that accepts (Discord, PTB and
/// Canary use slots 0–9).
pub fn connect() -> io::Result<Box<dyn Stream>> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "Discord is not running");
    for path in candidates() {
        match open(&path) {
            Ok(s) => return Ok(s),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(windows)]
fn candidates() -> Vec<String> {
    (0..10).map(|i| format!(r"\\.\pipe\discord-ipc-{i}")).collect()
}

#[cfg(windows)]
fn open(path: &str) -> io::Result<Box<dyn Stream>> {
    let f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    Ok(Box::new(f))
}

#[cfg(unix)]
fn candidates() -> Vec<String> {
    let mut bases: Vec<String> =
        ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().filter_map(|k| std::env::var(k).ok()).collect();
    bases.push("/tmp".into());
    let mut out = Vec::new();
    for base in bases {
        // Native, Flatpak and Snap installs.
        for sub in ["", "/app/com.discordapp.Discord", "/snap.discord"] {
            for i in 0..10 {
                out.push(format!("{base}{sub}/discord-ipc-{i}"));
            }
        }
    }
    out
}

#[cfg(unix)]
fn open(path: &str) -> io::Result<Box<dyn Stream>> {
    Ok(Box::new(std::os::unix::net::UnixStream::connect(path)?))
}

#[cfg(not(any(windows, unix)))]
fn candidates() -> Vec<String> {
    Vec::new()
}

#[cfg(not(any(windows, unix)))]
fn open(_path: &str) -> io::Result<Box<dyn Stream>> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "unsupported OS"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn frames_round_trip() {
        let payload = serde_json::json!({ "v": 1, "client_id": "123" });
        let bytes = encode(OP_HANDSHAKE, &payload);
        assert_eq!(&bytes[..4], &0u32.to_le_bytes());
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize, bytes.len() - 8);
        let mut cur = Cursor::new(bytes);
        let (op, value) = read_frame(&mut cur).unwrap();
        assert_eq!((op, value), (OP_HANDSHAKE, payload));
    }

    #[test]
    fn rejects_oversized_frames() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(MAX_FRAME + 1).to_le_bytes());
        assert!(read_frame(&mut Cursor::new(bytes)).is_err());
    }
}
