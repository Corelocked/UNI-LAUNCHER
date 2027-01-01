use std::time::{SystemTime, UNIX_EPOCH};

/// Join a path a launcher's file gives relative to a game's folder. `None` for
/// anything that could point outside it.
pub fn join_inside(base: &std::path::Path, relative: &str) -> Option<std::path::PathBuf> {
    use std::path::{Component, Path};
    let relative = relative.trim().replace('\\', "/");
    if relative.is_empty() || relative.contains(':') {
        return None;
    }
    let path = Path::new(&relative);
    path.components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        .then(|| path.components().filter(|c| *c != Component::CurDir).fold(base.to_path_buf(), |p, c| p.join(c)))
}

pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Key used to auto-group the same game across platforms.
///
/// Lowercases, drops trademark symbols and punctuation, collapses whitespace,
/// and strips a leading "the". Deliberately conservative: false merges are
/// worse than missed ones, and users can merge by hand.
pub fn normalize_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut last_space = true;
    for ch in title.chars() {
        if matches!(ch, '™' | '®' | '©') {
            continue;
        }
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
            last_space = false;
        } else if !last_space && (ch.is_whitespace() || matches!(ch, '-' | ':' | '_' | '.' | '/')) {
            out.push(' ');
            last_space = true;
        }
    }
    let trimmed = out.trim_end();
    trimmed.strip_prefix("the ").unwrap_or(trimmed).to_string()
}

/// Sort key for A–Z ordering: normalized, without a leading article.
pub fn sort_title(title: &str) -> String {
    normalize_title(title)
}

/// The program registered for a URL scheme (`steam://`, `riotclient://`...),
/// from `HKCR\<scheme>\shell\open\command`. Only returns existing files.
#[cfg(windows)]
pub fn protocol_handler_exe(scheme: &str) -> Option<std::path::PathBuf> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CLASSES_ROOT;
    let cmd: String = RegKey::predef(HKEY_CLASSES_ROOT)
        .open_subkey(format!(r"{scheme}\shell\open\command"))
        .ok()?
        .get_value("")
        .ok()?;
    first_command_token(&cmd).map(std::path::PathBuf::from).filter(|p| p.is_file())
}

#[cfg(not(windows))]
pub fn protocol_handler_exe(_scheme: &str) -> Option<std::path::PathBuf> {
    None
}

/// The program part of a command line (`"C:\a b\x.exe" --flag` → `C:\a b\x.exe`).
pub fn first_command_token(cmd: &str) -> Option<String> {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        rest.split_once('"').map(|(exe, _)| exe.to_string())
    } else {
        cmd.split_whitespace().next().map(str::to_string)
    }
}

/// Split a Windows command line into arguments: whitespace separates, double
/// quotes group (and are removed). Enough for launcher-written command lines;
/// backslash escapes are not interpreted.
pub fn split_command_line(cmd: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut has_token = false;
    for ch in cmd.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                has_token = true;
            }
            c if c.is_whitespace() && !quoted => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        args.push(current);
    }
    args
}

/// One program from Windows' installed-apps list
/// (`...\CurrentVersion\Uninstall\<key>`), which several launchers use to
/// register the games they install.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UninstallEntry {
    /// The registry subkey name (often a GUID or a launcher-specific id).
    pub key: String,
    pub display_name: Option<String>,
    pub publisher: Option<String>,
    pub install_location: Option<std::path::PathBuf>,
    pub uninstall_string: Option<String>,
    pub display_icon: Option<String>,
}

/// Every installed-apps entry, machine-wide (64- and 32-bit views) and per-user.
#[cfg(windows)]
pub fn uninstall_entries() -> Vec<UninstallEntry> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const ROOTS: [(winreg::HKEY, &str); 3] = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ];
    let text = |k: &RegKey, name: &str| {
        k.get_value::<String, _>(name).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    let mut out = Vec::new();
    for (hive, path) in ROOTS {
        let Ok(root) = RegKey::predef(hive).open_subkey(path) else { continue };
        for name in root.enum_keys().flatten() {
            let Ok(k) = root.open_subkey(&name) else { continue };
            out.push(UninstallEntry {
                display_name: text(&k, "DisplayName"),
                publisher: text(&k, "Publisher"),
                install_location: text(&k, "InstallLocation").map(|s| std::path::PathBuf::from(s.trim_matches('"'))),
                uninstall_string: text(&k, "UninstallString"),
                display_icon: text(&k, "DisplayIcon"),
                key: name,
            });
        }
    }
    out
}

#[cfg(not(windows))]
pub fn uninstall_entries() -> Vec<UninstallEntry> {
    Vec::new()
}

/// Open another app's SQLite database without ever writing to it. A plain
/// read-only open can fail on a WAL database while its app is closed (no
/// `-shm` file); `immutable=1` then reads the checkpointed file without locks.
pub fn open_sqlite_read_only(path: &std::path::Path) -> Result<rusqlite::Connection, String> {
    use rusqlite::{Connection, OpenFlags};
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI;
    let plain = Connection::open_with_flags(path, flags).and_then(|c| {
        c.busy_timeout(std::time::Duration::from_secs(2))?;
        c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))?;
        Ok(c)
    });
    plain.or_else(|first| {
        tracing::debug!("read-only open of {} failed ({first}), retrying immutable", path.display());
        Connection::open_with_flags(format!("file:{}?immutable=1", sqlite_uri_path(path)), flags)
            .map_err(|e| e.to_string())
    })
}

fn sqlite_uri_path(path: &std::path::Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            ' ' => out.push_str("%20"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            '%' => out.push_str("%25"),
            c => out.push(c),
        }
    }
    if out.as_bytes().get(1) == Some(&b':') { format!("/{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_command_lines() {
        assert_eq!(
            split_command_line(r#"--lang=enUS --uid=wow --displayname="World of Warcraft" "" x"#),
            ["--lang=enUS", "--uid=wow", "--displayname=World of Warcraft", "", "x"]
        );
        assert!(split_command_line("   ").is_empty());
    }

    #[test]
    fn normalizes_across_store_spellings() {
        assert_eq!(normalize_title("DOOM Eternal™"), normalize_title("Doom Eternal"));
        assert_eq!(normalize_title("The Witcher 3: Wild Hunt"), "witcher 3 wild hunt");
        assert_eq!(normalize_title("  Half-Life 2 "), "half life 2");
        assert_ne!(normalize_title("Half-Life 2"), normalize_title("Half-Life"));
    }

    #[test]
    fn takes_the_program_from_a_command_line() {
        assert_eq!(first_command_token(r#""C:\a b\x.exe" -- "%1""#).as_deref(), Some(r"C:\a b\x.exe"));
        assert_eq!(first_command_token(r"C:\x.exe %1").as_deref(), Some(r"C:\x.exe"));
        assert_eq!(first_command_token("  "), None);
    }
}
