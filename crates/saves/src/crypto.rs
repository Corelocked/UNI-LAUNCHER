//! End-to-end encryption for snapshot repositories.
//!
//! A passphrase is stretched with Argon2id into a 256-bit repository key.
//! Every object is sealed with XChaCha20-Poly1305 using a random 192-bit nonce
//! and the object's key (its path in the repository) as associated data, so a
//! blob cannot be swapped for another one undetected. The passphrase is never
//! stored; the derived key is kept only in the OS keychain.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use ugl_core::{Error, Result};
use zeroize::Zeroize;

const MAGIC: &[u8; 5] = b"UGLE1";
const NONCE_LEN: usize = 24;
const CHECK_PLAINTEXT: &[u8] = b"ugl-saves key check v1";
const CHECK_AAD: &[u8] = b"repo.json";

/// Argon2id parameters, stored (with the salt) in the repository so any
/// machine with the passphrase can derive the same key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfParams {
    pub alg: String,
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
    pub salt: String,
}

impl KdfParams {
    /// OWASP's recommended Argon2id baseline (19 MiB, 2 passes).
    pub fn generate() -> Self {
        Self { alg: "argon2id".into(), m_kib: 19 * 1024, t: 2, p: 1, salt: B64.encode(crate::random_bytes::<16>()) }
    }
}

#[derive(Clone)]
pub struct RepoKey([u8; 32]);

impl Drop for RepoKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for RepoKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RepoKey(..)")
    }
}

impl RepoKey {
    pub fn derive(passphrase: &str, kdf: &KdfParams) -> Result<Self> {
        if kdf.alg != "argon2id" {
            return Err(Error::Unsupported(format!("key derivation {}", kdf.alg)));
        }
        // Refuse absurd parameters from a tampered repo.json (memory exhaustion).
        if kdf.m_kib > 1024 * 1024 || kdf.t > 20 || kdf.p == 0 || kdf.p > 16 {
            return Err(Error::parse("repository encryption settings", "unreasonable Argon2 parameters"));
        }
        let salt = B64.decode(&kdf.salt).map_err(|e| Error::parse("repository salt", e))?;
        let params =
            argon2::Params::new(kdf.m_kib, kdf.t, kdf.p, Some(32)).map_err(|e| Error::parse("Argon2 parameters", e))?;
        let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut key = [0u8; 32];
        argon.hash_password_into(passphrase.as_bytes(), &salt, &mut key).map_err(|e| Error::parse("passphrase", e))?;
        Ok(Self(key))
    }

    pub fn to_base64(&self) -> String {
        B64.encode(self.0)
    }

    pub fn from_base64(s: &str) -> Result<Self> {
        let mut bytes = B64.decode(s.trim()).map_err(|e| Error::parse("stored repository key", e))?;
        let key: [u8; 32] =
            bytes.as_slice().try_into().map_err(|_| Error::parse("stored repository key", "wrong length"))?;
        bytes.zeroize();
        Ok(Self(key))
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&self.0).into())
    }

    pub fn seal(&self, aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
        let nonce = crate::random_bytes::<NONCE_LEN>();
        let ct = self
            .cipher()
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: plaintext, aad })
            .expect("XChaCha20-Poly1305 encryption cannot fail for in-memory buffers");
        let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ct.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    pub fn open(&self, aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
        let body = sealed
            .strip_prefix(MAGIC.as_slice())
            .filter(|b| b.len() >= NONCE_LEN + 16)
            .ok_or_else(|| Error::parse("encrypted backup", "not an encrypted object"))?;
        let (nonce, ct) = body.split_at(NONCE_LEN);
        self.cipher().decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad }).map_err(|_| {
            Error::parse("encrypted backup", "decryption failed (wrong passphrase or the file was modified)")
        })
    }

    /// The value stored next to the KDF parameters to recognize a wrong passphrase.
    pub fn check_blob(&self) -> String {
        B64.encode(self.seal(CHECK_AAD, CHECK_PLAINTEXT))
    }

    pub fn verify(&self, check_blob: &str) -> Result<()> {
        let sealed = B64.decode(check_blob).map_err(|e| Error::parse("repository key check", e))?;
        match self.open(CHECK_AAD, &sealed) {
            Ok(p) if p == CHECK_PLAINTEXT => Ok(()),
            _ => Err(Error::Secret("wrong passphrase for this backup location".into())),
        }
    }

    /// Folder name for a game in an encrypted repository, so game titles are
    /// not visible to the storage provider.
    pub fn blind(&self, name: &str) -> String {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.0).expect("HMAC accepts any key length");
        mac.update(b"game-dir:");
        mac.update(name.as_bytes());
        crate::hex(&mac.finalize().into_bytes()[..16])
    }
}

pub fn is_sealed(blob: &[u8]) -> bool {
    blob.starts_with(MAGIC)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fast_params() -> KdfParams {
        KdfParams { m_kib: 64, t: 1, ..KdfParams::generate() }
    }

    #[test]
    fn seal_open_roundtrip_and_tamper_detection() {
        let kdf = fast_params();
        let key = RepoKey::derive("correct horse", &kdf).unwrap();
        let sealed = key.seal(b"games/a/1.tzst", b"hello");
        assert!(is_sealed(&sealed));
        assert_eq!(key.open(b"games/a/1.tzst", &sealed).unwrap(), b"hello");
        // wrong associated data (blob moved to another path)
        assert!(key.open(b"games/b/1.tzst", &sealed).is_err());
        // flipped bit
        let mut bad = sealed.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(key.open(b"games/a/1.tzst", &bad).is_err());
        // same passphrase + salt derives the same key; another passphrase does not
        let check = key.check_blob();
        RepoKey::derive("correct horse", &kdf).unwrap().verify(&check).unwrap();
        assert!(RepoKey::derive("wrong", &kdf).unwrap().verify(&check).is_err());
        // keychain round trip
        let restored = RepoKey::from_base64(&key.to_base64()).unwrap();
        assert_eq!(restored.open(b"games/a/1.tzst", &sealed).unwrap(), b"hello");
        assert_eq!(key.blind("celeste"), restored.blind("celeste"));
        assert_ne!(key.blind("celeste"), key.blind("hades"));
    }

    #[test]
    fn rejects_hostile_kdf_params() {
        let kdf = KdfParams { m_kib: u32::MAX, ..fast_params() };
        assert!(RepoKey::derive("x", &kdf).is_err());
    }
}
