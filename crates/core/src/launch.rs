use crate::{Error, LaunchSpec, Result};
use std::path::Path;
use std::process::{Command, Stdio};

/// Start a launch spec without waiting for it. The spawned process is fully
/// detached so closing the launcher never takes a game down with it.
pub fn run(spec: &LaunchSpec) -> Result<()> {
    tracing::info!(?spec, "launching");
    match spec {
        LaunchSpec::Uri { uri } => {
            open::that_detached(uri).map_err(|e| Error::Launch(format!("could not open {uri}: {e}")))
        }
        LaunchSpec::Exec { program, args, cwd } => {
            let mut cmd = Command::new(program);
            cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            if let Some(dir) = cwd.as_deref().or_else(|| program.parent()).filter(|d| d.is_dir()) {
                cmd.current_dir(dir);
            }
            detach(&mut cmd);
            cmd.spawn().map(drop).map_err(|e| Error::Launch(format!("could not start {}: {e}", program.display())))
        }
        LaunchSpec::PackagedApp { aumid } => run_packaged(aumid),
    }
}

#[cfg(windows)]
fn run_packaged(aumid: &str) -> Result<()> {
    // explorer.exe resolves shell:AppsFolder\<AUMID> to the packaged app's
    // activation. M3 replaces this with IApplicationActivationManager so the
    // tracker gets the process id directly.
    let mut cmd = Command::new("explorer.exe");
    cmd.arg(format!(r"shell:AppsFolder\{aumid}"));
    detach(&mut cmd);
    cmd.spawn().map(drop).map_err(|e| Error::Launch(format!("could not activate {aumid}: {e}")))
}

#[cfg(not(windows))]
fn run_packaged(aumid: &str) -> Result<()> {
    Err(Error::Unsupported(format!("packaged app {aumid} can only be launched on Windows")))
}

#[cfg(windows)]
fn detach(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(not(windows))]
fn detach(_cmd: &mut Command) {}

pub fn open_folder(path: &Path) -> Result<()> {
    if !path.is_dir() {
        return Err(Error::NotFound(path.display().to_string()));
    }
    open::that_detached(path).map_err(|e| Error::io(path, e))
}
