use std::time::{SystemTime, UNIX_EPOCH};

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

#[cfg(test)]
mod tests {
    use super::*;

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
