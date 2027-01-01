use crate::{AppState, tray};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager, State};
use ugl_core::{Error, Result};

#[derive(Default)]
pub struct Desktop {
    quick: AtomicBool,
    measuring: tokio::sync::Mutex<()>,
    #[cfg(windows)]
    shortcut: tokio::sync::Mutex<Option<native::Binding>>,
}

impl Desktop {
    pub async fn shortcut_active(&self) -> bool {
        #[cfg(windows)]
        return self.shortcut.lock().await.is_some();
        #[cfg(not(windows))]
        false
    }
}

pub fn quick(app: &AppHandle) {
    app.state::<Desktop>().quick.store(true, Ordering::Release);
    tray::show_main(app);
    let _ = app.emit("launcher://quick", ());
}

#[tauri::command]
pub fn take_quick(state: State<'_, Desktop>) -> bool {
    state.quick.swap(false, Ordering::AcqRel)
}

#[tauri::command]
pub async fn shortcut_set(app: AppHandle, key: String) -> Result<()> {
    #[cfg(windows)]
    {
        let state = app.state::<Desktop>();
        let mut current = state.shortcut.lock().await;
        if current.as_ref().is_some_and(|binding| binding.key == key) {
            return Ok(());
        }
        let new = if key.is_empty() { None } else { Some(native::bind(app.clone(), &key)?) };
        app.state::<AppState>().library.set_setting("desktop:shortcut", &key).await?;
        *current = new;
        Ok(())
    }
    #[cfg(not(windows))]
    Err(Error::Unsupported("Windows only".into()))
}

#[tauri::command]
pub fn startup_mode(mode: Option<String>) -> Result<String> {
    #[cfg(windows)]
    return native::startup(mode);
    #[cfg(not(windows))]
    Ok("off".into())
}

/// Free bytes on the drive holding `dir`, when known.
pub fn free_space(dir: &std::path::Path) -> Option<u64> {
    #[cfg(windows)]
    return native::space(&dir.to_string_lossy()).map(|(free, _)| free);
    #[cfg(not(windows))]
    {
        let _ = dir;
        None
    }
}

#[derive(Serialize)]
pub struct Storage {
    sizes: std::collections::HashMap<i64, u64>,
    drives: std::collections::BTreeMap<String, (u64, u64)>,
}

// Only scan directories from local discovery. Never follow junctions out of an install.
fn directory_size(root: &std::path::Path) -> Option<u64> {
    if !root.is_absolute() || root.parent()?.parent().is_none() {
        return None;
    }
    let mut total = 0u64;
    let mut visited = false;
    let entries = walkdir::WalkDir::new(root).follow_root_links(false).into_iter().filter_entry(|e| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            !e.metadata().is_ok_and(|m| m.file_attributes() & 0x400 != 0)
        }
        #[cfg(not(windows))]
        true
    });
    for entry in entries {
        let entry = entry.ok()?;
        visited = true;
        if entry.file_type().is_file() {
            total = total.checked_add(entry.metadata().ok()?.len())?;
        }
    }
    visited.then_some(total)
}

#[tauri::command]
pub async fn storage_report(state: State<'_, AppState>, desktop: State<'_, Desktop>) -> Result<Storage> {
    let _guard = desktop.measuring.lock().await;
    let games = state.library.list().await?;
    tokio::task::spawn_blocking(move || {
        let mut report = Storage { sizes: Default::default(), drives: Default::default() };
        let mut cache = std::collections::HashMap::new();
        for source in games.into_iter().flat_map(|g| g.sources).filter(|s| s.installed) {
            let Some(dir) = source.install_dir else { continue };
            #[cfg(windows)]
            if let Some(raw) = dir.get(..3).filter(|r| r.ends_with(":\\") || r.ends_with(":/")) {
                let root = format!("{}:\\", raw.chars().next().unwrap().to_ascii_uppercase());
                if !report.drives.contains_key(&root)
                    && let Some(space) = native::space(&root)
                {
                    report.drives.insert(root, space);
                }
            }
            // A manually added shortcut can live in a shared folder like Desktop.
            if source.platform == ugl_core::PlatformId::Manual {
                continue;
            }
            if let Some(size) = *cache.entry(dir.clone()).or_insert_with(|| directory_size(dir.as_ref())) {
                report.sizes.insert(source.id, size);
            }
        }
        report
    })
    .await
    .map_err(|e| Error::Task(e.to_string()))
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::Threading::GetCurrentThreadId,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };

    pub fn space(root: &str) -> Option<(u64, u64)> {
        let path: Vec<_> = root.encode_utf16().chain(Some(0)).collect();
        let (mut free, mut total) = (0, 0);
        // SAFETY: null-terminated drive root and valid output pointers.
        (unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, null_mut()) } != 0).then_some((free, total))
    }

    pub struct Binding {
        thread: u32,
        pub key: String,
    }
    impl Drop for Binding {
        fn drop(&mut self) {
            // SAFETY: only the dedicated message thread owns this queue.
            unsafe {
                PostThreadMessageW(self.thread, WM_QUIT, 0, 0);
            }
        }
    }

    pub fn bind(app: AppHandle, key: &str) -> Result<Binding> {
        let vk = match key {
            "Ctrl+Alt+G" => b'G',
            "Ctrl+Alt+U" => b'U',
            "Ctrl+Alt+Space" => b' ',
            _ => return Err(Error::parse("shortcut", "unsupported key")),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new().name("quick-launch".into()).spawn(move || {
            // SAFETY: register and release on the same thread, with its own message queue.
            unsafe {
                let mut msg = MSG::default();
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                if RegisterHotKey(null_mut(), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, vk.into()) == 0 {
                    let _ = tx.send(Err(std::io::Error::last_os_error()));
                    return;
                }
                if tx.send(Ok(GetCurrentThreadId())).is_ok() {
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        if msg.message == WM_HOTKEY {
                            quick(&app);
                        }
                    }
                }
                UnregisterHotKey(null_mut(), 1);
            }
        })?;
        let thread = rx.recv().map_err(|e| Error::Task(e.to_string()))??;
        Ok(Binding { thread, key: key.into() })
    }

    pub fn startup(mode: Option<String>) -> Result<String> {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let path = r"Software\Microsoft\Windows\CurrentVersion\Run";
        let key = if mode.is_some() {
            user.create_subkey(path)?.0
        } else {
            match user.open_subkey(path) {
                Ok(key) => key,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok("off".into()),
                Err(e) => return Err(e.into()),
            }
        };
        const NAME: &str = "Uni Launcher";
        let command = format!("\"{}\"", std::env::current_exe()?.display());
        let tray = format!("{command} --tray");
        match mode.as_deref() {
            Some("off") => {
                if let Err(e) = key.delete_value(NAME)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(e.into());
                }
            }
            Some("window") => key.set_value(NAME, &command)?,
            Some("tray") => key.set_value(NAME, &tray)?,
            Some(_) => return Err(Error::parse("startup", "invalid mode")),
            None => {}
        }
        let value: String = key.get_value(NAME).unwrap_or_default();
        Ok(if value == tray {
            "tray"
        } else if value == command {
            "window"
        } else {
            "off"
        }
        .into())
    }
}
