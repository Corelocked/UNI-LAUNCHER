use crate::{Error, Result};
use std::path::PathBuf;

/// Per-user application directories (`%APPDATA%\ugl\Unified Game Launcher\...` on Windows).
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Result<Self> {
        let dirs = directories::ProjectDirs::from("dev", "ugl", "Unified Game Launcher")
            .ok_or_else(|| Error::NotFound("user home directory".into()))?;
        let paths = Self { data_dir: dirs.data_dir().to_path_buf(), cache_dir: dirs.cache_dir().to_path_buf() };
        for dir in [&paths.data_dir, &paths.cache_dir] {
            std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
        }
        Ok(paths)
    }

    pub fn database(&self) -> PathBuf {
        self.data_dir.join("library.sqlite3")
    }
}
