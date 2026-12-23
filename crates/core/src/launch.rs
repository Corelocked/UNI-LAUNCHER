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
            match cmd.spawn() {
                Ok(_) => Ok(()),
                // Games like Genshin Impact or Honkai: Star Rail demand admin in
                // their manifest; only the shell can show the UAC prompt for them.
                Err(e) if e.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED) => {
                    tracing::info!("{} requires elevation, starting through the shell", program.display());
                    shell_execute(program, args, cwd.as_deref().or_else(|| program.parent()))
                }
                Err(e) => Err(Error::Launch(format!("could not start {}: {e}", program.display()))),
            }
        }
        LaunchSpec::PackagedApp { aumid } => run_packaged(aumid),
    }
}

const ERROR_ELEVATION_REQUIRED: i32 = 740;

/// Start a program through `ShellExecuteExW`, which elevates programs whose
/// manifest requires it (the user sees the normal UAC prompt).
#[cfg(windows)]
fn shell_execute(program: &Path, args: &[String], cwd: Option<&Path>) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let file = wide(program.as_os_str());
    let params = wide(std::ffi::OsStr::new(&join_command_line(args)));
    let dir = cwd.filter(|d| d.is_dir()).map(|d| wide(d.as_os_str()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpFile: file.as_ptr(),
        lpParameters: params.as_ptr(),
        lpDirectory: dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: every pointer in `info` refers to a NUL-terminated buffer that
    // outlives the call; no process handle is requested, so none leaks.
    if unsafe { ShellExecuteExW(&mut info) } != 0 {
        Ok(())
    } else {
        let e = std::io::Error::last_os_error();
        Err(Error::Launch(format!("could not start {}: {e}", program.display())))
    }
}

#[cfg(not(windows))]
fn shell_execute(program: &Path, _args: &[String], _cwd: Option<&Path>) -> Result<()> {
    Err(Error::Launch(format!("could not start {}: elevation required", program.display())))
}

/// Build a Windows command line from arguments using the MSVC CRT quoting
/// rules (the inverse of `CommandLineToArgvW`).
fn join_command_line(args: &[String]) -> String {
    let mut out = String::new();
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{0b}', '"']) {
            out.push_str(arg);
            continue;
        }
        out.push('"');
        let mut backslashes = 0;
        for ch in arg.chars() {
            match ch {
                '\\' => backslashes += 1,
                '"' => {
                    out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                    out.push('"');
                    backslashes = 0;
                }
                c => {
                    out.extend(std::iter::repeat_n('\\', backslashes));
                    out.push(c);
                    backslashes = 0;
                }
            }
        }
        out.extend(std::iter::repeat_n('\\', backslashes * 2));
        out.push('"');
    }
    out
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

#[cfg(test)]
mod tests {
    use super::join_command_line;

    #[test]
    fn quotes_like_the_crt() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(join_command_line(&args(&["-a", "b"])), "-a b");
        assert_eq!(join_command_line(&args(&["", "x y"])), r#""" "x y""#);
        assert_eq!(join_command_line(&args(&[r"C:\a b\"])), r#""C:\a b\\""#);
        assert_eq!(join_command_line(&args(&[r#"say "hi""#])), r#""say \"hi\"""#);
        assert_eq!(join_command_line(&args(&[r"C:\plain\path"])), r"C:\plain\path");
    }
}
