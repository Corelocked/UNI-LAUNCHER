//! The build manifest: a zstd-compressed protobuf listing every file of a game
//! version and the chunks it is made of.
//!
//! ```text
//! Manifest { repeated File files = 1; }
//! File     { string name = 1; repeated Chunk chunks = 2; int32 type = 3;
//!            int64 size = 4; string md5 = 5; }
//! Chunk    { string id = 1; string md5 (uncompressed) = 2; int64 offset = 3;
//!            int64 compressed_size = 4; int64 size = 5; ... }
//! ```
//!
//! Only these few fields are needed, so they are read directly instead of
//! pulling in a protobuf code generator.

use crate::{Error, Result};

/// A game file made of chunks, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Path inside the game folder, `/`-separated.
    pub name: String,
    pub size: u64,
    /// Lowercase hex.
    pub md5: String,
    pub chunks: Vec<Chunk>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Name on the download server.
    pub id: String,
    /// Lowercase hex MD5 of the uncompressed data.
    pub md5: String,
    /// Where the chunk goes in its file.
    pub offset: u64,
    pub compressed_size: u64,
    pub size: u64,
}

/// `type` of directory entries.
const TYPE_DIRECTORY: u64 = 64;
/// Chunks are a few MB; anything far bigger is a broken manifest.
const MAX_CHUNK: u64 = 256 << 20;

pub fn parse(data: &[u8]) -> Result<Vec<File>> {
    let mut files = Vec::new();
    let mut r = Reader(data);
    while let Some((field, value)) = r.field()? {
        if let (1, Value::Bytes(b)) = (field, value)
            && let Some(file) = parse_file(b)?
        {
            files.push(file);
        }
    }
    if files.is_empty() {
        return Err(bad("it lists no files"));
    }
    Ok(files)
}

fn parse_file(data: &[u8]) -> Result<Option<File>> {
    let mut file = File { name: String::new(), size: 0, md5: String::new(), chunks: Vec::new() };
    let mut kind = 0;
    let mut r = Reader(data);
    while let Some((field, value)) = r.field()? {
        match (field, value) {
            (1, Value::Bytes(b)) => file.name = text(b)?.replace('\\', "/"),
            (2, Value::Bytes(b)) => file.chunks.push(parse_chunk(b)?),
            (3, Value::Number(n)) => kind = n,
            (4, Value::Number(n)) => file.size = n,
            (5, Value::Bytes(b)) => file.md5 = text(b)?.to_ascii_lowercase(),
            _ => {}
        }
    }
    if kind == TYPE_DIRECTORY {
        return Ok(None);
    }
    if !safe_name(&file.name) {
        return Err(bad(format!("unsafe file name {:?}", file.name)));
    }
    if !is_md5(&file.md5) {
        return Err(bad(format!("{} has no checksum", file.name)));
    }
    // The chunks must cover the file exactly, without gaps or overlaps.
    file.chunks.sort_by_key(|c| c.offset);
    let mut end = 0u64;
    for c in &file.chunks {
        if c.offset != end || c.size == 0 {
            return Err(bad(format!("{} has a gap at byte {end}", file.name)));
        }
        end = end.checked_add(c.size).ok_or_else(|| bad("file size overflow"))?;
    }
    if end != file.size {
        return Err(bad(format!("{} is {} bytes but its chunks cover {end}", file.name, file.size)));
    }
    Ok(Some(file))
}

fn parse_chunk(data: &[u8]) -> Result<Chunk> {
    let mut chunk = Chunk { id: String::new(), md5: String::new(), offset: 0, compressed_size: 0, size: 0 };
    let mut r = Reader(data);
    while let Some((field, value)) = r.field()? {
        match (field, value) {
            (1, Value::Bytes(b)) => chunk.id = text(b)?,
            (2, Value::Bytes(b)) => chunk.md5 = text(b)?.to_ascii_lowercase(),
            (3, Value::Number(n)) => chunk.offset = n,
            (4, Value::Number(n)) => chunk.compressed_size = n,
            (5, Value::Number(n)) => chunk.size = n,
            _ => {}
        }
    }
    let id_ok = !chunk.id.is_empty() && chunk.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !id_ok || !is_md5(&chunk.md5) || chunk.size > MAX_CHUNK || chunk.compressed_size > MAX_CHUNK {
        return Err(bad(format!("invalid chunk {:?}", chunk.id)));
    }
    Ok(chunk)
}

/// Whether a manifest path stays inside the game folder on Windows.
pub fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\\', ':', '\0', '*', '?', '"', '<', '>', '|'])
        && name.split('/').all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
        && !name.to_ascii_lowercase().starts_with(crate::STAGING_DIR)
}

fn is_md5(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn text(b: &[u8]) -> Result<String> {
    std::str::from_utf8(b).map(str::to_string).map_err(|_| bad("invalid text"))
}

fn bad(detail: impl std::fmt::Display) -> Error {
    Error::Server(format!("unexpected build manifest: {detail}"))
}

enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Skipped,
}

/// Minimal protobuf wire-format reader.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn varint(&mut self) -> Result<u64> {
        let mut out = 0u64;
        for shift in (0..64).step_by(7) {
            let (&b, rest) = self.0.split_first().ok_or_else(|| bad("it ends early"))?;
            self.0 = rest;
            out |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(bad("number too long"))
    }

    fn take(&mut self, n: u64) -> Result<&'a [u8]> {
        let n = usize::try_from(n).ok().filter(|n| *n <= self.0.len()).ok_or_else(|| bad("it ends early"))?;
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn field(&mut self) -> Result<Option<(u64, Value<'a>)>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let tag = self.varint()?;
        let value = match tag & 7 {
            0 => Value::Number(self.varint()?),
            1 => self.take(8).map(|_| Value::Skipped)?,
            2 => {
                let len = self.varint()?;
                Value::Bytes(self.take(len)?)
            }
            5 => self.take(4).map(|_| Value::Skipped)?,
            other => return Err(bad(format!("unknown field type {other}"))),
        };
        Ok(Some((tag >> 3, value)))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn varint(mut n: u64, out: &mut Vec<u8>) {
        while n >= 0x80 {
            out.push(n as u8 | 0x80);
            n >>= 7;
        }
        out.push(n as u8);
    }
    fn number(field: u64, n: u64, out: &mut Vec<u8>) {
        varint(field << 3, out);
        varint(n, out);
    }
    fn bytes(field: u64, b: &[u8], out: &mut Vec<u8>) {
        varint(field << 3 | 2, out);
        varint(b.len() as u64, out);
        out.extend(b);
    }

    pub(crate) fn encode(files: &[File]) -> Vec<u8> {
        let mut out = Vec::new();
        for f in files {
            let mut buf = Vec::new();
            bytes(1, f.name.as_bytes(), &mut buf);
            for c in &f.chunks {
                let mut chunk = Vec::new();
                bytes(1, c.id.as_bytes(), &mut chunk);
                bytes(2, c.md5.as_bytes(), &mut chunk);
                number(3, c.offset, &mut chunk);
                number(4, c.compressed_size, &mut chunk);
                number(5, c.size, &mut chunk);
                bytes(2, &chunk, &mut buf);
            }
            number(4, f.size, &mut buf);
            bytes(5, f.md5.as_bytes(), &mut buf);
            bytes(1, &buf, &mut out);
        }
        out
    }

    #[test]
    fn rejects_paths_outside_the_game() {
        for bad in ["../a", "/a", "a//b", "C:/a", "a/../b", "a\\b", "", "a/b.", "a:stream", ".unilauncher-update/x"] {
            assert!(!safe_name(bad), "{bad:?}");
        }
        assert!(safe_name("StarRail_Data/StreamingAssets/a b.block"));
    }

    #[test]
    fn rejects_truncated_and_gappy_manifests() {
        let md5 = "0".repeat(32);
        let chunk = Chunk { id: "c1".into(), md5: md5.clone(), offset: 0, compressed_size: 3, size: 5 };
        let file = File { name: "a.bin".into(), size: 5, md5, chunks: vec![chunk] };
        let good = encode(std::slice::from_ref(&file));
        assert_eq!(parse(&good).unwrap(), std::slice::from_ref(&file));
        assert!(parse(&good[..good.len() - 1]).is_err());
        assert!(parse(&encode(&[File { size: 6, ..file }])).is_err());
    }
}
