//! The taskbar that comes with the launcher: Smooth, a program of its own.
//! It lives in its own folder and updates itself; here it is set up from the
//! copy in our installer, started, stopped and removed. To Windows it is a part
//! of the launcher: it has no entry of its own among the apps, nor in Start.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use ugl_core::{Error, Result};

/// Arguments the installer starts us with; no window is opened then.
pub const SETUP: &str = "--taskbar-setup";
pub const UPDATE: &str = "--taskbar-update";

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct TaskbarState {
    /// The version on this PC, if any.
    installed: Option<String>,
    /// The version in our installer, if it came along.
    bundled: Option<String>,
    running: bool,
    /// Starts with Windows.
    startup: bool,
    /// The installer or the launcher has asked before.
    offered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarAction {
    Install,
    Start,
    Stop,
    Settings,
    Remove,
    StartupOn,
    StartupOff,
    /// Remember that the question was asked.
    Offered,
}

/// `0.7.2-15` as numbers; anything else counts as older than everything.
fn number(version: &str) -> Option<[u32; 4]> {
    let (main, revision) = version.trim().split_once('-').unwrap_or((version.trim(), "0"));
    let mut parts = main.split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??, revision.parse().ok()?];
    parts.next().is_none().then_some(all)
}

/// What `smooth --version` prints: `Smooth 0.7.2-15`.
fn told(line: &str) -> Option<String> {
    let version = line.trim().strip_prefix("Smooth ")?;
    number(version).map(|_| version.to_owned())
}

/// The one on the PC updates itself and is often ahead of ours. It must never be replaced by an older one.
fn newer(bundled: &str, installed: Option<&str>) -> bool {
    installed.is_none_or(|i| number(bundled) > number(i))
}

/// What the installer asked for, before any window is made. Returns whether there was something to do.
pub fn from_installer() -> bool {
    let Some(what) = std::env::args().nth(1).filter(|a| a == SETUP || a == UPDATE) else { return false };
    #[cfg(windows)]
    {
        let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("taskbar")));
        let done = dir.ok_or_else(|| Error::NotFound("taskbar".into())).and_then(|d| match what.as_str() {
            SETUP => native::set_up(&d),
            _ => native::refresh(&d),
        });
        if let Err(e) = done {
            tracing::error!("taskbar: {e}");
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    let _ = what;
    true
}

#[tauri::command]
pub async fn taskbar_state(app: AppHandle) -> Result<TaskbarState> {
    #[cfg(windows)]
    return blocking(move || Ok(native::state(&folder(&app)?))).await;
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(TaskbarState::default())
    }
}

#[tauri::command]
pub async fn taskbar_do(app: AppHandle, action: TaskbarAction) -> Result<TaskbarState> {
    #[cfg(windows)]
    return blocking(move || {
        let dir = folder(&app)?;
        native::act(&dir, action)?;
        Ok(native::state(&dir))
    })
    .await;
    #[cfg(not(windows))]
    {
        let _ = (app, action);
        Err(Error::Unsupported("Windows only".into()))
    }
}

#[cfg(windows)]
fn folder(app: &AppHandle) -> Result<std::path::PathBuf> {
    app.path().resource_dir().map(|d| d.join("taskbar")).map_err(|e| Error::Task(e.to_string()))
}

#[cfg(windows)]
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Error::Task(e.to_string()))?
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Smooth";
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Task Manager's switch for programs that start with Windows.
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const OURS: &str = r"Software\Uni Launcher";
    const NAME: &str = "Smooth";

    fn user() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }
    fn program() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Programs\Smooth\smooth.exe"))
    }
    /// It updates itself, so only the program knows. One too broken to say counts as very old, and is replaced.
    fn installed() -> Option<String> {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let program = program().filter(|p| p.is_file())?;
        let said = Command::new(program).arg("--version").creation_flags(NO_WINDOW).output().ok();
        Some(said.and_then(|o| told(&String::from_utf8_lossy(&o.stdout))).unwrap_or_else(|| "0.0.0".into()))
    }
    fn gone(result: std::io::Result<()>) -> std::io::Result<()> {
        match result {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
    /// From now on it belongs to the launcher, and goes with it. Its settings stay as they are.
    fn take_over() -> Result<()> {
        gone(user().delete_subkey_all(ENTRY))?;
        if let Some(roaming) = std::env::var_os("APPDATA") {
            let start = PathBuf::from(roaming).join(r"Microsoft\Windows\Start Menu\Programs");
            // The second is what it was called before it was ours.
            for link in ["Uni Launcher taskbar.lnk", "Smooth.lnk"] {
                gone(std::fs::remove_file(start.join(link)))?;
            }
        }
        Ok(())
    }
    fn bundled(dir: &Path) -> Option<String> {
        #[derive(Deserialize)]
        struct About {
            version: String,
        }
        if !dir.join("smooth-setup.exe").is_file() || !windows_11() {
            return None;
        }
        let about: About = serde_json::from_str(include_str!("../taskbar/smooth.json")).ok()?;
        Some(about.version)
    }
    /// It needs Windows 11; the launcher does not.
    fn windows_11() -> bool {
        let about = RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let build = about.and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"));
        build.is_ok_and(|b| b.parse::<u32>().is_ok_and(|b| b >= 22000))
    }
    fn running() -> bool {
        let class: Vec<u16> = "SmoothShellHost\0".encode_utf16().collect();
        // SAFETY: a null-terminated class name, and no title.
        unsafe { !FindWindowW(class.as_ptr(), std::ptr::null()).is_null() }
    }
    fn startup() -> bool {
        let off = user()
            .open_subkey(APPROVED)
            .and_then(|k| k.get_raw_value(NAME))
            .is_ok_and(|v| v.bytes.first().is_some_and(|b| b & 1 != 0));
        !off && user().open_subkey(RUN).is_ok_and(|k| k.get_value::<String, _>(NAME).is_ok())
    }
    fn set_startup(on: bool) -> Result<()> {
        if let Ok(k) = user().open_subkey_with_flags(APPROVED, winreg::enums::KEY_SET_VALUE) {
            gone(k.delete_value(NAME))?;
        }
        let run = user().create_subkey(RUN)?.0;
        if on {
            run.set_value(NAME, &format!("\"{}\"", there()?.display()))?;
        } else {
            gone(run.delete_value(NAME))?;
        }
        Ok(())
    }
    fn there() -> Result<PathBuf> {
        program().filter(|p| p.is_file()).ok_or_else(|| Error::NotFound("the taskbar".into()))
    }
    fn wait_for(on: bool) -> Result<()> {
        let since = Instant::now();
        while running() != on {
            if since.elapsed() > Duration::from_secs(15) {
                let what = if on { "The taskbar did not start" } else { "The taskbar is still running" };
                return Err(Error::Task(what.into()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    pub fn state(dir: &Path) -> TaskbarState {
        TaskbarState {
            installed: installed(),
            bundled: bundled(dir),
            running: running(),
            startup: startup(),
            offered: user().open_subkey(OURS).is_ok_and(|k| k.get_value::<u32, _>("TaskbarOffered").is_ok()),
        }
    }

    /// Bring ours, unless the one that is there is as new. The first time it offers all that Smooth's own setup does.
    pub fn set_up(dir: &Path) -> Result<()> {
        let ours = bundled(dir).ok_or_else(|| Error::NotFound("the taskbar's setup file".into()))?;
        let first = installed().is_none();
        if newer(&ours, installed().as_deref()) {
            let mut setup = Command::new(dir.join("smooth-setup.exe"));
            if !first {
                setup.arg("--install");
            }
            // It says itself what went wrong.
            if !setup.status()?.success() {
                return Err(Error::Task("The taskbar could not be set up".into()));
            }
        } else if !running() {
            Command::new(there()?).spawn()?;
        }
        take_over()?;
        if first {
            set_startup(true)?;
        }
        wait_for(true)
    }
    /// After an update of ours. Who has switched the taskbar off does not get it back that way.
    pub fn refresh(dir: &Path) -> Result<()> {
        match installed() {
            Some(_) if running() => set_up(dir),
            Some(_) => take_over(),
            None => Ok(()),
        }
    }

    pub fn act(dir: &Path, action: TaskbarAction) -> Result<()> {
        match action {
            TaskbarAction::Install => set_up(dir),
            // On and off hold after a restart too.
            TaskbarAction::Start => {
                set_startup(true)?;
                if !running() {
                    Command::new(there()?).spawn()?;
                }
                wait_for(true)
            }
            TaskbarAction::Stop => {
                set_startup(false)?;
                Command::new(there()?).arg("--quit").status()?;
                wait_for(false)
            }
            // Started a second time, it opens the settings of the one that runs.
            TaskbarAction::Settings => {
                if !running() {
                    return Err(Error::Task("Turn the taskbar on first".into()));
                }
                Command::new(there()?).spawn()?;
                Ok(())
            }
            TaskbarAction::Remove => {
                // It asks for itself. Only if the answer was yes, this entry is gone afterwards; without a name nobody sees it.
                user().create_subkey(ENTRY)?;
                Command::new(there()?).arg("--uninstall").status()?;
                if user().open_subkey(ENTRY).is_ok() {
                    return take_over();
                }
                // Its file goes a moment later.
                let since = Instant::now();
                while there().is_ok() && since.elapsed() < Duration::from_secs(8) {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Ok(())
            }
            TaskbarAction::StartupOn => set_startup(true),
            TaskbarAction::StartupOff => set_startup(false),
            TaskbarAction::Offered => Ok(user().create_subkey(OURS)?.0.set_value("TaskbarOffered", &1u32)?),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_taskbar_is_never_replaced_by_an_older_one() {
        assert!(newer("0.7.2-15", None));
        assert!(
            newer("0.7.2-15", Some("0.7.2-14")) && newer("0.7.2-15", Some("0.7.2")) && newer("0.8.0", Some("0.7.2-15"))
        );
        assert!(
            !newer("0.7.2-15", Some("0.7.2-15"))
                && !newer("0.7.2-9", Some("0.7.2-15"))
                && !newer("0.7.2-15", Some("0.7.3"))
        );
        assert!(newer("0.7.2-15", Some("?")), "one that cannot be read is replaced");
    }

    #[test]
    fn the_program_says_its_version() {
        assert_eq!(told("Smooth 0.7.2-15\r\n").as_deref(), Some("0.7.2-15"));
        assert_eq!(told("\nSmooth 0.8.0\n").as_deref(), Some("0.8.0"));
        assert_eq!((told(""), told("Smooth"), told("Other 1.2.3")), (None, None, None));
    }

    #[test]
    fn the_bundled_version_is_the_one_that_is_fetched() {
        let about: serde_json::Value = serde_json::from_str(include_str!("../taskbar/smooth.json")).unwrap();
        let (version, url) = (about["version"].as_str().unwrap(), about["url"].as_str().unwrap());
        assert!(number(version).is_some() && url.ends_with(&format!("-{version}-setup.exe")));
        assert_eq!(about["sha256"].as_str().unwrap().len(), 64);
    }

    #[test]
    fn actions_have_the_names_the_page_uses() {
        for (name, action) in [("install", TaskbarAction::Install), ("startup_off", TaskbarAction::StartupOff)] {
            assert_eq!(serde_json::from_value::<TaskbarAction>(name.into()).unwrap(), action);
        }
    }

    /// Somebody who has Smooth already, in folders and a registry of the test's own. Smooth itself is only asked for its version.
    /// Needs `taskbar/smooth-setup.exe`, and a Smooth that runs: `cargo test -p ugl-app takes_over -- --ignored`
    #[cfg(windows)]
    #[test]
    #[ignore = "changes the variables of the whole process, and needs a running Smooth"]
    fn takes_over_a_smooth_that_is_there() {
        use super::native::{act, refresh, state};
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegOverridePredefKey(key: isize, new: isize) -> i32;
        }
        const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Smooth";
        const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

        let bundle = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("taskbar");
        let own = format!(r"Software\UniLauncherTest{}", std::process::id());
        let dir = std::env::temp_dir().join(format!("uni-takeover-{}", std::process::id()));
        let (program, link) = (
            dir.join(r"local\Programs\Smooth\smooth.exe"),
            dir.join(r"roaming\Microsoft\Windows\Start Menu\Programs\Smooth.lnk"),
        );
        let settings = dir.join(r"roaming\Smooth\settings.json");
        for f in [&program, &link, &settings] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        }
        std::fs::copy(bundle.join("smooth-setup.exe"), &program).unwrap();
        let newer_link = link.with_file_name("Uni Launcher taskbar.lnk");
        std::fs::write(&link, "a shortcut").unwrap();
        std::fs::write(&newer_link, "a shortcut").unwrap();
        std::fs::write(&settings, "{}").unwrap();

        let real = RegKey::predef(HKEY_CURRENT_USER);
        let (test, _) = real.create_subkey(&own).unwrap();
        // SAFETY: the key is open until it is given back below; this test runs alone.
        unsafe {
            std::env::set_var("LOCALAPPDATA", dir.join("local"));
            std::env::set_var("APPDATA", dir.join("roaming"));
            assert_eq!(RegOverridePredefKey(HKEY_CURRENT_USER as isize, test.raw_handle() as isize), 0);
        }
        let outcome = std::panic::catch_unwind(|| {
            let user = RegKey::predef(HKEY_CURRENT_USER);
            let has = |key: &str, value: &str| user.open_subkey(key).is_ok_and(|k| k.get_raw_value(value).is_ok());
            assert!(!has(RUN, "Smooth"), "not the real registry");
            user.create_subkey(ENTRY).unwrap().0.set_value("DisplayName", &"Smooth").unwrap();
            user.create_subkey(RUN).unwrap().0.set_value("Other", &"stays").unwrap();

            let before = state(&bundle);
            assert!(before.running, "start Smooth first");
            // Were they not the same, a real setup would begin.
            assert!(before.installed.is_some() && before.installed == before.bundled, "{before:?}");
            assert!(!before.startup && !before.offered);

            refresh(&bundle).unwrap();
            assert!(user.open_subkey(ENTRY).is_err() && !link.exists() && !newer_link.exists(), "no entry of its own");
            assert!(program.is_file() && settings.is_file(), "it and its settings stay");
            assert!(!state(&bundle).startup, "off stays off");
            refresh(&bundle).unwrap();

            act(&bundle, TaskbarAction::Start).unwrap();
            let run: String = user.open_subkey(RUN).unwrap().get_value("Smooth").unwrap();
            assert_eq!(run, format!("\"{}\"", program.display()));
            act(&bundle, TaskbarAction::Install).unwrap();
            assert!(state(&bundle).startup, "on stays on");
            act(&bundle, TaskbarAction::StartupOff).unwrap();
            act(&bundle, TaskbarAction::StartupOff).unwrap();
            assert!(!state(&bundle).startup && has(RUN, "Other"));
            act(&bundle, TaskbarAction::Offered).unwrap();
            assert!(state(&bundle).offered);
        });
        // SAFETY: gives the real one back.
        unsafe { RegOverridePredefKey(HKEY_CURRENT_USER as isize, 0) };
        drop(test);
        real.delete_subkey_all(&own).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        if let Err(e) = outcome {
            std::panic::resume_unwind(e);
        }
    }
}
