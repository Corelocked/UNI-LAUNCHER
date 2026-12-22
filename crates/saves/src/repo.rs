//! Snapshot repository layout on a storage backend:
//!
//! ```text
//! ugl-saves/repo.json                 format + encryption parameters (never secret)
//! ugl-saves/games/<game>/<id>.tzst    zstd tar of the save files (sealed if encrypted)
//! ugl-saves/games/<game>/<id>.json    SnapshotMeta (sealed if encrypted)
//! ```
//!
//! The archive is written before its description, so a description only
//! exists for complete snapshots. In encrypted repositories the `<game>`
//! folder name is a keyed hash, so the provider can't see which games you own.

use crate::backend::CloudStorageProvider;
use crate::crypto::{KdfParams, RepoKey};
use crate::snapshot::{self, SnapshotMeta};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use ugl_core::{Error, Result};

const ROOT: &str = "ugl-saves";
const FORMAT_NAME: &str = "ugl-saves";
const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptionInfo {
    pub kdf: KdfParams,
    /// Sealed known plaintext, to recognize a wrong passphrase.
    pub check: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoInfo {
    pub format: String,
    pub version: u32,
    pub created_at: i64,
    #[serde(default)]
    pub encryption: Option<EncryptionInfo>,
}

impl RepoInfo {
    pub fn encrypted(&self) -> bool {
        self.encryption.is_some()
    }
}

pub struct Repo {
    store: Arc<dyn CloudStorageProvider>,
    key: Option<RepoKey>,
}

impl Repo {
    /// Read `repo.json`, if this location holds a repository.
    pub async fn probe(store: &dyn CloudStorageProvider) -> Result<Option<RepoInfo>> {
        let Some(raw) = store.get(&format!("{ROOT}/repo.json")).await? else { return Ok(None) };
        let info: RepoInfo = serde_json::from_slice(&raw).map_err(|e| Error::parse("repo.json", e))?;
        if info.format != FORMAT_NAME {
            return Err(Error::parse("repo.json", "not a save backup repository"));
        }
        if info.version > FORMAT_VERSION {
            return Err(Error::Unsupported(
                "this backup location was written by a newer version of the launcher".into(),
            ));
        }
        Ok(Some(info))
    }

    /// Create a repository (encrypted when a passphrase is given). Returns the
    /// derived key to keep in the keychain.
    pub async fn init(
        store: Arc<dyn CloudStorageProvider>,
        passphrase: Option<&str>,
        now: i64,
    ) -> Result<(Self, Option<RepoKey>)> {
        if Self::probe(store.as_ref()).await?.is_some() {
            return Err(Error::Unsupported("this location already contains a save backup repository".into()));
        }
        let (key, encryption) = match passphrase {
            Some(p) => {
                let kdf = KdfParams::generate();
                let p = p.to_string();
                let kdf2 = kdf.clone();
                let key = tokio::task::spawn_blocking(move || RepoKey::derive(&p, &kdf2))
                    .await
                    .map_err(crate::task_err)??;
                let check = key.check_blob();
                (Some(key), Some(EncryptionInfo { kdf, check }))
            }
            None => (None, None),
        };
        let info = RepoInfo { format: FORMAT_NAME.into(), version: FORMAT_VERSION, created_at: now, encryption };
        store.put(&format!("{ROOT}/repo.json"), serde_json::to_vec_pretty(&info)?).await?;
        Ok((Self { store, key: key.clone() }, key))
    }

    /// Derive and verify the key of an encrypted repository.
    pub async fn unlock(info: &RepoInfo, passphrase: &str) -> Result<RepoKey> {
        let enc = info
            .encryption
            .clone()
            .ok_or_else(|| Error::Unsupported("this backup location is not encrypted".into()))?;
        let p = passphrase.to_string();
        let key =
            tokio::task::spawn_blocking(move || RepoKey::derive(&p, &enc.kdf)).await.map_err(crate::task_err)??;
        key.verify(&info.encryption.as_ref().expect("checked above").check)?;
        Ok(key)
    }

    /// Open a repository whose info was probed, with its key if encrypted.
    pub fn open(store: Arc<dyn CloudStorageProvider>, info: &RepoInfo, key: Option<RepoKey>) -> Result<Self> {
        match (&info.encryption, &key) {
            (Some(enc), Some(k)) => k.verify(&enc.check)?,
            (Some(_), None) => {
                return Err(Error::Secret("this backup location is encrypted; enter its passphrase".into()));
            }
            (None, _) => {}
        }
        Ok(Self { store, key: if info.encrypted() { key } else { None } })
    }

    pub fn describe(&self) -> String {
        self.store.describe()
    }

    pub fn encrypted(&self) -> bool {
        self.key.is_some()
    }

    fn game_dir(&self, game: &str) -> String {
        let slug = crate::slug(game);
        let name = match &self.key {
            Some(k) => k.blind(&slug),
            None => slug,
        };
        format!("{ROOT}/games/{name}/")
    }

    fn seal(&self, key: &str, data: Vec<u8>) -> Vec<u8> {
        match &self.key {
            Some(k) => k.seal(key.as_bytes(), &data),
            None => data,
        }
    }

    fn unseal(&self, key: &str, data: Vec<u8>) -> Result<Vec<u8>> {
        match &self.key {
            Some(k) => k.open(key.as_bytes(), &data),
            None if crate::crypto::is_sealed(&data) => Err(Error::Secret("this backup is encrypted".into())),
            None => Ok(data),
        }
    }

    /// Store a snapshot of `game` (the manifest name or title the folder is named after).
    pub async fn put(&self, game: &str, meta: &SnapshotMeta, archive: Vec<u8>) -> Result<()> {
        if !snapshot::valid_id(&meta.id) {
            return Err(Error::parse("snapshot id", &meta.id));
        }
        let dir = self.game_dir(game);
        let archive_key = format!("{dir}{}.tzst", meta.id);
        let meta_key = format!("{dir}{}.json", meta.id);
        let sealed = self.seal(&archive_key, archive);
        self.store.put(&archive_key, sealed).await?;
        let json = serde_json::to_vec(meta)?;
        self.store.put(&meta_key, self.seal(&meta_key, json)).await
    }

    /// All complete snapshots of `game`, newest first. Unreadable entries
    /// (damaged, or sealed with another key) are skipped.
    pub async fn list(&self, game: &str) -> Result<Vec<SnapshotMeta>> {
        let dir = self.game_dir(game);
        let objects = self.store.list(&dir).await?;
        let mut ids: Vec<String> = objects
            .iter()
            .filter_map(|o| o.key.strip_prefix(&dir)?.strip_suffix(".json"))
            .filter(|id| snapshot::valid_id(id))
            .map(str::to_string)
            .collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            match self.meta(&dir, &id).await {
                Ok(Some(m)) => out.push(m),
                Ok(None) => {}
                Err(e) => tracing::warn!(id, "skipping unreadable snapshot: {e}"),
            }
        }
        Ok(out)
    }

    async fn meta(&self, dir: &str, id: &str) -> Result<Option<SnapshotMeta>> {
        let key = format!("{dir}{id}.json");
        let Some(raw) = self.store.get(&key).await? else { return Ok(None) };
        let meta: SnapshotMeta = serde_json::from_slice(&self.unseal(&key, raw)?)?;
        if meta.id != id {
            return Err(Error::parse("snapshot", "description does not match its file name"));
        }
        Ok(Some(meta))
    }

    pub async fn latest(&self, game: &str) -> Result<Option<SnapshotMeta>> {
        // Ids sort by time, so only the newest description has to be read.
        let dir = self.game_dir(game);
        let objects = self.store.list(&dir).await?;
        let mut ids: Vec<&str> = objects
            .iter()
            .filter_map(|o| o.key.strip_prefix(&dir)?.strip_suffix(".json"))
            .filter(|id| snapshot::valid_id(id))
            .collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        for id in ids {
            match self.meta(&dir, id).await {
                Ok(Some(m)) => return Ok(Some(m)),
                Ok(None) => {}
                Err(e) => tracing::warn!(id, "skipping unreadable snapshot: {e}"),
            }
        }
        Ok(None)
    }

    /// The snapshot's description and (decrypted) archive.
    pub async fn fetch(&self, game: &str, id: &str) -> Result<(SnapshotMeta, Vec<u8>)> {
        if !snapshot::valid_id(id) {
            return Err(Error::parse("snapshot id", id));
        }
        let dir = self.game_dir(game);
        let meta = self.meta(&dir, id).await?.ok_or_else(|| Error::NotFound(format!("backup {id}")))?;
        let key = format!("{dir}{id}.tzst");
        let raw = self.store.get(&key).await?.ok_or_else(|| Error::NotFound(format!("backup data {id}")))?;
        Ok((meta, self.unseal(&key, raw)?))
    }

    pub async fn delete(&self, game: &str, id: &str) -> Result<()> {
        if !snapshot::valid_id(id) {
            return Err(Error::parse("snapshot id", id));
        }
        let dir = self.game_dir(game);
        // Description first: a snapshot without one is invisible.
        self.store.delete(&format!("{dir}{id}.json")).await?;
        self.store.delete(&format!("{dir}{id}.tzst")).await
    }

    /// Keep the newest `keep` snapshots. Returns how many were deleted.
    pub async fn prune(&self, game: &str, keep: usize) -> Result<usize> {
        let dir = self.game_dir(game);
        let objects = self.store.list(&dir).await?;
        let mut ids: Vec<String> = objects
            .iter()
            .filter_map(|o| o.key.strip_prefix(&dir)?.strip_suffix(".json"))
            .filter(|id| snapshot::valid_id(id))
            .map(str::to_string)
            .collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        let mut removed = 0;
        for id in ids.iter().skip(keep.max(1)) {
            self.delete(game, id).await?;
            removed += 1;
        }
        // Archives orphaned by an interrupted upload. Only ones older than the
        // newest complete snapshot: a newer one may still be uploading.
        for o in &objects {
            if let Some(id) = o.key.strip_prefix(&dir).and_then(|k| k.strip_suffix(".tzst"))
                && snapshot::valid_id(id)
                && !ids.iter().any(|i| i == id)
                && ids.first().is_some_and(|newest| id < newest.as_str())
            {
                self.store.delete(&o.key).await?;
            }
        }
        Ok(removed)
    }
}
