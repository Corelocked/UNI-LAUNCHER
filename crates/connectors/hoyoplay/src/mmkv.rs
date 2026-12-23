//! Minimal reader for unencrypted MMKV files, the key-value store HoYoPlay
//! keeps its per-game state in (`gamedata.dat`).
//!
//! Layout: a little-endian `u32` with the number of used bytes, then that
//! many bytes of protobuf-style data: a varint placeholder for the item count,
//! followed by `(varint len, key bytes, varint len, value bytes)` pairs. MMKV
//! only ever appends, so a later pair overrides an earlier one with the same
//! key and an empty value deletes it. String values carry their own varint
//! length prefix inside the value bytes.

use std::collections::HashMap;

/// All live string values, keyed by MMKV key. Returns `None` when the bytes
/// are not a plain MMKV file (e.g. encrypted or truncated past repair).
pub fn read_strings(bytes: &[u8]) -> Option<HashMap<String, String>> {
    let used = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let data = bytes.get(4..4usize.checked_add(used)?)?;
    let mut pos = 0;
    varint(data, &mut pos)?; // item-count placeholder
    let mut out = HashMap::new();
    while pos < data.len() {
        // A torn final write leaves a partial pair; keep what was read so far.
        let Some(key) = chunk(data, &mut pos) else { break };
        let Some(value) = chunk(data, &mut pos) else { break };
        let Ok(key) = std::str::from_utf8(key) else { continue };
        if value.is_empty() {
            out.remove(key);
            continue;
        }
        let mut inner = 0;
        let Some(text) = chunk(value, &mut inner).and_then(|s| std::str::from_utf8(s).ok()) else {
            continue; // not a string value
        };
        out.insert(key.to_string(), text.to_string());
    }
    Some(out)
}

fn chunk<'a>(data: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let len = usize::try_from(varint(data, pos)?).ok()?;
    let end = pos.checked_add(len)?;
    let out = data.get(*pos..end)?;
    *pos = end;
    Some(out)
}

fn varint(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *data.get(*pos)?;
        *pos += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

/// Encode string pairs the way MMKV does (tests only).
#[cfg(test)]
pub fn encode(pairs: &[(&str, &str)]) -> Vec<u8> {
    fn put_varint(out: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            out.push((v as u8) | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }
    fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
        put_varint(out, b.len() as u64);
        out.extend_from_slice(b);
    }
    let mut body = Vec::new();
    put_varint(&mut body, 0x00ff_ffff);
    for (k, v) in pairs {
        put_bytes(&mut body, k.as_bytes());
        if v.is_empty() {
            put_varint(&mut body, 0);
        } else {
            let mut inner = Vec::new();
            put_bytes(&mut inner, v.as_bytes());
            put_bytes(&mut body, &inner);
        }
    }
    let mut out = (body.len() as u32).to_le_bytes().to_vec();
    out.extend(body);
    out.resize(out.len().max(4096), 0); // MMKV files are page-sized
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_writes_win_and_empty_deletes() {
        let bytes = encode(&[("a", "1"), ("b", "2"), ("a", "3"), ("b", ""), ("c", &"x".repeat(300))]);
        let map = read_strings(&bytes).unwrap();
        assert_eq!(map.get("a").map(String::as_str), Some("3"));
        assert!(!map.contains_key("b"));
        assert_eq!(map["c"].len(), 300);
    }

    #[test]
    fn rejects_garbage_and_tolerates_torn_tail() {
        assert!(read_strings(&[1, 2]).is_none());
        assert!(read_strings(&[0xff, 0xff, 0xff, 0x7f, 0]).is_none());
        let mut bytes = encode(&[("a", "1")]);
        let used = u32::from_le_bytes(bytes[..4].try_into().unwrap()) + 3;
        bytes[..4].copy_from_slice(&used.to_le_bytes());
        // Three zero bytes past the real data: an empty key and a missing value.
        assert_eq!(read_strings(&bytes).unwrap().get("a").map(String::as_str), Some("1"));
    }
}
