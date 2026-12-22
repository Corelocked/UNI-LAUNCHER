use super::Library;
use crate::util::unix_now;
use crate::{Error, LaunchSpec, Result, launch};
use rusqlite::{OptionalExtension, params};
use std::path::PathBuf;

impl Library {
    /// Start a source. Not-installed copies run their store's install flow instead.
    pub async fn launch(&self, source_id: i64) -> Result<()> {
        let (spec, record_play) = self
            .with_db(move |conn| {
                let row = conn
                    .query_row(
                        "SELECT launch_json, extra_args_json, exe_override, installed, install_json
                         FROM game_sources WHERE id = ?1",
                        [source_id],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, Option<String>>(1)?,
                                r.get::<_, Option<String>>(2)?,
                                r.get::<_, bool>(3)?,
                                r.get::<_, Option<String>>(4)?,
                            ))
                        },
                    )
                    .optional()?
                    .ok_or_else(|| Error::NotFound(format!("source {source_id}")))?;
                let (launch_json, args_json, exe_override, installed, install_json) = row;
                let extra: Vec<String> = args_json.map(|j| serde_json::from_str(&j)).transpose()?.unwrap_or_default();
                let spec = match (exe_override, installed) {
                    (Some(exe), _) => {
                        let program = PathBuf::from(exe);
                        let cwd = program.parent().map(PathBuf::from);
                        LaunchSpec::Exec { program, args: extra, cwd }
                    }
                    (None, true) => serde_json::from_str::<LaunchSpec>(&launch_json)?.with_extra_args(&extra),
                    (None, false) => {
                        let json = install_json.ok_or_else(|| Error::Launch("this copy is not installed".into()))?;
                        return Ok((serde_json::from_str::<LaunchSpec>(&json)?, false));
                    }
                };
                Ok((spec, true))
            })
            .await?;
        tokio::task::spawn_blocking(move || launch::run(&spec)).await.map_err(|e| Error::Task(e.to_string()))??;
        // A failed launch or opening an installer isn't play history.
        if record_play {
            self.with_db(move |conn| {
                conn.execute("UPDATE game_sources SET launched_at = ?1 WHERE id = ?2", params![unix_now(), source_id])?;
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    pub async fn uninstall(&self, source_id: i64) -> Result<()> {
        let spec = self
            .with_db(move |conn| {
                let json: Option<String> = conn
                    .query_row("SELECT uninstall_json FROM game_sources WHERE id = ?1", [source_id], |r| r.get(0))
                    .optional()?
                    .flatten();
                let json = json.ok_or_else(|| Error::Unsupported("this platform has no uninstall action".into()))?;
                Ok(serde_json::from_str::<LaunchSpec>(&json)?)
            })
            .await?;
        tokio::task::spawn_blocking(move || launch::run(&spec)).await.map_err(|e| Error::Task(e.to_string()))?
    }

    pub async fn open_install_folder(&self, source_id: i64) -> Result<()> {
        let dir = self
            .with_db(move |conn| {
                conn.query_row("SELECT install_dir FROM game_sources WHERE id = ?1", [source_id], |r| {
                    r.get::<_, Option<String>>(0)
                })
                .optional()?
                .flatten()
                .ok_or_else(|| Error::NotFound("install folder".into()))
            })
            .await?;
        launch::open_folder(&PathBuf::from(dir))
    }

    pub async fn set_overrides(
        &self,
        source_id: i64,
        extra_args: Vec<String>,
        exe_override: Option<String>,
    ) -> Result<()> {
        self.with_db(move |conn| {
            let args_json = (!extra_args.is_empty()).then(|| serde_json::to_string(&extra_args)).transpose()?;
            let exe = exe_override.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            if let Some(exe) = &exe
                && !PathBuf::from(exe).is_file()
            {
                return Err(Error::NotFound(format!("executable {exe}")));
            }
            let n = conn.execute(
                "UPDATE game_sources SET extra_args_json = ?1, exe_override = ?2 WHERE id = ?3",
                params![args_json, exe, source_id],
            )?;
            if n == 0 {
                return Err(Error::NotFound(format!("source {source_id}")));
            }
            Ok(())
        })
        .await
    }
}
