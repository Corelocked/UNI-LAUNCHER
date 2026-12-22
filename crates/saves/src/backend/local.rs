//! A plain folder. Pointing it at a OneDrive / Google Drive / Dropbox folder
//! makes that provider's own sync client carry the backups to the cloud.

use super::{CloudStorageProvider, ObjectMeta, check_key};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use ugl_core::{Error, Result};

pub struct LocalFolder {
    root: PathBuf,
}

impl LocalFolder {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn path(&self, key: &str) -> Result<PathBuf> {
        check_key(key.trim_end_matches('/'))?;
        Ok(key.split('/').filter(|s| !s.is_empty()).fold(self.root.clone(), |p, seg| p.join(seg)))
    }
}

#[async_trait]
impl CloudStorageProvider for LocalFolder {
    fn describe(&self) -> String {
        self.root.display().to_string()
    }

    async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        let path = self.path(key)?;
        tokio::task::spawn_blocking(move || write_atomic(&path, &data)).await.map_err(crate::task_err)?
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let path = self.path(key)?;
        match tokio::fs::read(&path).await {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::io(path, e)),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<ObjectMeta>> {
        let dir = self.path(prefix)?;
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            if !dir.is_dir() {
                return Ok(out);
            }
            for entry in walkdir::WalkDir::new(&dir).follow_links(false) {
                let entry = entry.map_err(|e| Error::IoBare(e.into()))?;
                if !entry.file_type().is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy();
                // In-flight temp files of an interrupted write.
                if name.starts_with(".ugl-tmp-") {
                    continue;
                }
                let Ok(rel) = entry.path().strip_prefix(&root) else { continue };
                let key = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                out.push(ObjectMeta { key, size });
            }
            Ok(out)
        })
        .await
        .map_err(crate::task_err)?
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let path = self.path(key)?;
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::io(path, e)),
        }
    }
}

/// Write to a temp file in the same folder, flush, then rename over the
/// target, so a crash or a sync client never sees a half-written object.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = path.parent().ok_or_else(|| Error::NotFound(path.display().to_string()))?;
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let tmp = dir.join(format!(".ugl-tmp-{}", crate::hex(&crate::random_bytes::<6>())));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::io(path, e));
    }
    Ok(())
}
