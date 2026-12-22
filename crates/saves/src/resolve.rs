//! Resolve a game's save locations to concrete files, and translate between
//! absolute paths on this PC and *portable* paths.
//!
//! A portable path starts with a root token followed by a relative path, e.g.
//! `winAppData/Celeste/Saves/0.celeste` or `base/Saves/slot1.sav`. On restore,
//! each token is mapped to that folder on the current PC, so backups move
//! between machines with different user names, drives and install folders.

use crate::manifest::{FileRule, ManifestGame};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

const MAX_FILES: usize = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Store {
    Steam,
    Epic,
    Gog,
    Microsoft,
    Uplay,
    Other,
}

impl Store {
    /// The store name used in the manifest's `when` conditions.
    fn manifest_name(self) -> Option<&'static str> {
        match self {
            Self::Steam => Some("steam"),
            Self::Epic => Some("epic"),
            Self::Gog => Some("gog"),
            Self::Microsoft => Some("microsoft"),
            Self::Uplay => Some("uplay"),
            Self::Other => None,
        }
    }
}

const CURRENT_OS: &str = if cfg!(windows) {
    "windows"
} else if cfg!(target_os = "macos") {
    "mac"
} else {
    "linux"
};

#[derive(Debug, Clone)]
pub struct SaveFile {
    pub portable: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct Location {
    /// The manifest template (or the user's folder for custom locations).
    pub template: String,
    /// The template with this PC's folders filled in.
    pub resolved: String,
    pub files: usize,
    pub bytes: u64,
    pub custom: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SaveSet {
    #[serde(skip)]
    pub files: Vec<SaveFile>,
    pub locations: Vec<Location>,
    pub warnings: Vec<String>,
}

/// Known folders on this PC, by portable token.
#[derive(Debug, Clone, Default)]
pub struct Roots {
    entries: Vec<(&'static str, PathBuf)>,
}

impl Roots {
    /// The per-user and system folders of this PC.
    pub fn system() -> Self {
        let mut r = Self::default();
        let base = directories::BaseDirs::new();
        let user = directories::UserDirs::new();
        if let Some(b) = &base {
            r.set("home", b.home_dir().to_path_buf());
        }
        if cfg!(windows) {
            if let Some(b) = &base {
                r.set("winAppData", b.config_dir().to_path_buf());
                r.set("winLocalAppData", b.data_local_dir().to_path_buf());
                r.set("winLocalAppDataLow", b.home_dir().join("AppData").join("LocalLow"));
            }
            // Known-folder lookup, so a Documents folder redirected to OneDrive is found.
            if let Some(d) = user.as_ref().and_then(|u| u.document_dir()) {
                r.set("winDocuments", d.to_path_buf());
            }
            for (token, var) in [("winPublic", "PUBLIC"), ("winProgramData", "PROGRAMDATA"), ("winDir", "WINDIR")] {
                if let Some(v) = std::env::var_os(var) {
                    r.set(token, PathBuf::from(v));
                }
            }
        } else if let Some(b) = &base {
            r.set("xdgData", b.data_dir().to_path_buf());
            r.set("xdgConfig", b.config_dir().to_path_buf());
        }
        r
    }

    pub fn set(&mut self, token: &'static str, path: PathBuf) {
        self.entries.retain(|(t, _)| *t != token);
        self.entries.push((token, path));
    }

    pub fn with(mut self, token: &'static str, path: Option<PathBuf>) -> Self {
        if let Some(p) = path {
            self.set(token, p);
        }
        self
    }

    pub fn get(&self, token: &str) -> Option<&Path> {
        self.entries.iter().find(|(t, _)| *t == token).map(|(_, p)| p.as_path())
    }

    /// Portable path for an absolute path: the most specific known root wins.
    pub fn portable(&self, abs: &Path) -> String {
        let abs_parts = parts(abs);
        let best = self
            .entries
            .iter()
            .filter_map(|(token, root)| {
                let root_parts = parts(root);
                let matches = root_parts.len() < abs_parts.len()
                    && root_parts.iter().zip(&abs_parts).all(|(a, b)| eq_component(a, b));
                matches.then_some((*token, root_parts.len()))
            })
            .max_by_key(|(_, len)| *len);
        match best {
            Some((token, len)) => format!("{token}/{}", abs_parts[len..].join("/")),
            None => format!("abs/{}", abs_parts.join("/")),
        }
    }

    /// Where a portable path lives on this PC (`None` if its root is unknown here).
    pub fn locate(&self, portable: &str) -> Option<PathBuf> {
        let (token, rel) = portable.split_once('/')?;
        let segs: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
        if segs.is_empty() || segs.iter().any(|s| *s == ".." || *s == "." || s.contains(['\\', '\0'])) {
            return None;
        }
        let mut path = if token == "abs" {
            if cfg!(windows) {
                // The first segment must be a drive (`C:`).
                if !(segs[0].len() == 2 && segs[0].ends_with(':')) {
                    return None;
                }
                PathBuf::from(format!("{}\\", segs[0]))
            } else {
                PathBuf::from("/").join(segs[0])
            }
        } else {
            self.get(token)?.join(segs[0])
        };
        for s in &segs[1..] {
            path.push(s);
        }
        Some(path)
    }
}

/// Normal path components as strings (`C:` for a Windows drive).
fn parts(p: &Path) -> Vec<String> {
    p.components()
        .filter_map(|c| match c {
            Component::Prefix(pre) => Some(pre.as_os_str().to_string_lossy().trim_end_matches('\\').to_string()),
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

fn eq_component(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.to_lowercase() == b.to_lowercase() } else { a == b }
}

fn norm(p: &Path) -> String {
    let s = parts(p).join("/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// What we know about this PC's copy of the game.
#[derive(Debug, Clone)]
pub struct ResolveInput {
    pub install_dir: Option<PathBuf>,
    pub store: Store,
    /// The Steam installation (holds `userdata/<id>/<appid>`).
    pub steam_root: Option<PathBuf>,
    pub custom_paths: Vec<PathBuf>,
}

impl ResolveInput {
    /// The roots used for this game: system folders plus `base` and `root`.
    pub fn roots(&self) -> Roots {
        let root = match self.store {
            Store::Steam => self.steam_root.clone(),
            _ => self.install_dir.as_ref().and_then(|d| d.parent()).map(Path::to_path_buf),
        };
        Roots::system().with("root", root).with("base", self.install_dir.clone())
    }
}

/// Collect the save files of a game on this PC.
pub fn resolve(game: Option<&ManifestGame>, input: &ResolveInput) -> SaveSet {
    let roots = input.roots();
    let mut set = SaveSet::default();
    let mut seen = HashSet::new();

    if let Some(game) = game {
        for (template, rule) in &game.files {
            if !applies(rule, input.store) {
                continue;
            }
            let Some((pattern, shown)) = expand(template, game, input, &roots) else { continue };
            if !Path::new(&shown).is_absolute() {
                continue;
            }
            if too_broad(template) {
                set.warnings.push(format!("skipped an overly broad location: {template}"));
                continue;
            }
            let (files, bytes) = collect_glob(&pattern, &roots, &mut seen, &mut set);
            set.locations.push(Location { template: template.clone(), resolved: shown, files, bytes, custom: false });
        }
    }
    for custom in &input.custom_paths {
        let shown = custom.display().to_string();
        if !custom.is_absolute() || roots.entries.iter().any(|(_, r)| norm(r) == norm(custom)) {
            set.warnings.push(format!("skipped {shown}: choose a game's own save folder, not a system folder"));
            continue;
        }
        let (files, bytes) = collect_path(custom, &roots, &mut seen, &mut set);
        set.locations.push(Location { template: shown.clone(), resolved: shown, files, bytes, custom: true });
    }
    set
}

fn applies(rule: &FileRule, store: Store) -> bool {
    rule.when.is_empty()
        || rule.when.iter().any(|w| {
            w.os.as_deref().is_none_or(|os| os == CURRENT_OS)
                && w.store.as_deref().is_none_or(|s| Some(s) == store.manifest_name())
        })
}

/// Fill in placeholders; `None` if one is unknown on this PC. Returns the
/// glob pattern (substituted values escaped) and a display form.
fn expand(template: &str, game: &ManifestGame, input: &ResolveInput, roots: &Roots) -> Option<(String, String)> {
    let mut pattern = String::with_capacity(template.len() + 64);
    let mut shown = String::with_capacity(template.len() + 64);
    let mut rest = template;
    while let Some(start) = rest.find('<') {
        pattern.push_str(&rest[..start]);
        shown.push_str(&rest[..start]);
        let end = rest[start..].find('>')? + start;
        let name = &rest[start + 1..end];
        let value: String = match name {
            "storeUserId" => {
                pattern.push('*');
                shown.push('*');
                rest = &rest[end + 1..];
                continue;
            }
            "game" => input
                .install_dir
                .as_ref()
                .and_then(|d| d.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .or_else(|| game.install_dirs.first().cloned())?,
            "osUserName" => std::env::var("USERNAME").or_else(|_| std::env::var("USER")).ok()?,
            "base" | "root" | "home" | "winAppData" | "winLocalAppData" | "winLocalAppDataLow" | "winDocuments"
            | "winPublic" | "winProgramData" | "winDir" | "xdgData" | "xdgConfig" => {
                roots.get(name)?.to_string_lossy().into_owned()
            }
            // registry roots and anything new: not supported
            _ => return None,
        };
        pattern.push_str(&glob::Pattern::escape(&value));
        shown.push_str(&value);
        rest = &rest[end + 1..];
    }
    pattern.push_str(rest);
    shown.push_str(rest);
    Some((pattern, shown))
}

fn has_glob(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

/// Templates that would sweep up a whole system or install folder: nothing
/// (or only a wildcard) after the leading placeholders, e.g. `<base>`,
/// `<root>/<game>` or `<home>/**/*.sav`.
fn too_broad(template: &str) -> bool {
    let mut segs = template.split('/').filter(|s| !s.is_empty()).skip_while(|s| s.starts_with('<') && s.ends_with('>'));
    match segs.next() {
        None => true,
        Some(first) => has_glob(first),
    }
}

fn collect_glob(pattern: &str, roots: &Roots, seen: &mut HashSet<String>, set: &mut SaveSet) -> (usize, u64) {
    let options = glob::MatchOptions {
        case_sensitive: !cfg!(windows),
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    let Ok(paths) = glob::glob_with(pattern, options) else {
        set.warnings.push(format!("invalid pattern {pattern}"));
        return (0, 0);
    };
    let mut totals = (0, 0);
    for path in paths.flatten() {
        let (n, b) = collect_path(&path, roots, seen, set);
        totals.0 += n;
        totals.1 += b;
    }
    totals
}

fn collect_path(path: &Path, roots: &Roots, seen: &mut HashSet<String>, set: &mut SaveSet) -> (usize, u64) {
    let mut totals = (0usize, 0u64);
    let mut add = |p: &Path, size: u64, set: &mut SaveSet| {
        if set.files.len() >= MAX_FILES || !seen.insert(norm(p)) {
            return;
        }
        set.files.push(SaveFile { portable: roots.portable(p), path: p.to_path_buf() });
        totals.0 += 1;
        totals.1 += size;
    };
    let Ok(meta) = std::fs::metadata(path) else { return (0, 0) };
    if meta.is_file() {
        add(path, meta.len(), set);
    } else if meta.is_dir() {
        for entry in walkdir::WalkDir::new(path).follow_links(false).into_iter().flatten() {
            if entry.file_type().is_file() {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                add(entry.path(), size, set);
            }
        }
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::When;
    use std::collections::BTreeMap;

    fn rule(os: Option<&str>, store: Option<&str>) -> FileRule {
        FileRule {
            tags: vec!["save".into()],
            when: if os.is_none() && store.is_none() {
                vec![]
            } else {
                vec![When { os: os.map(Into::into), store: store.map(Into::into) }]
            },
        }
    }

    #[test]
    fn portable_paths_roundtrip() {
        let mut roots = Roots::default();
        let home = std::env::temp_dir().join("ugl-home");
        roots.set("home", home.clone());
        roots.set("winAppData", home.join("AppData").join("Roaming"));
        roots.set("base", home.join("Games").join("Celeste"));
        let save = home.join("AppData").join("Roaming").join("Celeste").join("0.celeste");
        let portable = roots.portable(&save);
        assert_eq!(portable, "winAppData/Celeste/0.celeste");
        assert_eq!(roots.locate(&portable).unwrap(), save);
        assert_eq!(roots.portable(&home.join("Games/Celeste/Saves/x.sav")), "base/Saves/x.sav");
        assert_eq!(roots.portable(&home.join("other.txt")), "home/other.txt");
        // traversal and unknown roots are refused
        assert!(roots.locate("winAppData/../../etc/passwd").is_none());
        assert!(roots.locate("xdgData/x").is_none());
        if cfg!(windows) {
            // case-insensitive on Windows
            let upper = PathBuf::from(save.to_string_lossy().to_uppercase());
            assert!(roots.portable(&upper).starts_with("winAppData/"));
            assert_eq!(roots.portable(Path::new(r"D:\Saves\x.sav")), "abs/D:/Saves/x.sav");
            assert_eq!(roots.locate("abs/D:/Saves/x.sav").unwrap(), PathBuf::from(r"D:\Saves\x.sav"));
        }
    }

    #[test]
    fn when_filters() {
        assert!(applies(&rule(None, None), Store::Epic));
        assert!(applies(&rule(Some(CURRENT_OS), None), Store::Other));
        assert!(applies(&rule(Some(CURRENT_OS), Some("steam")), Store::Steam));
        assert!(!applies(&rule(Some(CURRENT_OS), Some("steam")), Store::Epic));
        assert!(!applies(&rule(Some("plan9"), None), Store::Steam));
    }

    #[test]
    fn resolves_templates_globs_and_custom_folders() {
        let tmp = std::env::temp_dir().join(format!("ugl-resolve-{}", crate::hex(&crate::random_bytes::<4>())));
        let install = tmp.join("lib").join("steamapps").join("common").join("Game [GOTY]");
        std::fs::create_dir_all(install.join("Saves")).unwrap();
        std::fs::write(install.join("Saves").join("1.sav"), b"one").unwrap();
        std::fs::write(install.join("Saves").join("2.SAV"), b"two").unwrap();
        std::fs::write(install.join("Saves").join("notes.txt"), b"no").unwrap();
        let steam = tmp.join("Steam");
        std::fs::create_dir_all(steam.join("userdata").join("1234").join("99").join("remote")).unwrap();
        std::fs::write(steam.join("userdata/1234/99/remote/cloud.dat"), b"c").unwrap();
        let custom = tmp.join("Custom");
        std::fs::create_dir_all(custom.join("deep")).unwrap();
        std::fs::write(custom.join("deep").join("x.bin"), b"x").unwrap();

        let mut files = BTreeMap::new();
        files.insert("<base>/Saves/*.sav".to_string(), rule(None, None));
        files.insert("<root>/userdata/<storeUserId>/99/remote".to_string(), rule(None, Some("steam")));
        files.insert("<base>".to_string(), rule(None, None)); // whole install: refused
        files.insert("<winAppData>/<game>/**/*.cfg".to_string(), rule(Some("plan9"), None)); // other OS
        files.insert("HKEY_CURRENT_USER/x".to_string(), rule(None, None)); // no placeholder: no match
        let game = ManifestGame { name: "Game".into(), files, install_dirs: vec![] };
        let input = ResolveInput {
            install_dir: Some(install.clone()),
            store: Store::Steam,
            steam_root: Some(steam.clone()),
            custom_paths: vec![custom.clone()],
        };
        let set = resolve(Some(&game), &input);
        let mut portable: Vec<&str> = set.files.iter().map(|f| f.portable.as_str()).collect();
        portable.sort();
        let mut expected = vec!["abs", "base/Saves/1.sav", "root/userdata/1234/99/remote/cloud.dat"];
        if cfg!(windows) {
            expected.push("base/Saves/2.SAV"); // case-insensitive glob
        }
        expected.sort();
        // the custom folder maps to whichever known root contains the temp dir
        assert!(portable.iter().any(|p| p.ends_with("Custom/deep/x.bin")), "{portable:?}");
        portable.retain(|p| !p.ends_with("Custom/deep/x.bin"));
        expected.retain(|p| *p != "abs");
        assert_eq!(portable, expected);
        assert_eq!(set.warnings.len(), 1, "{:?}", set.warnings);
        assert!(too_broad("<root>/<game>") && too_broad("<home>/**/*.sav") && too_broad("<winDocuments>/*"));
        assert!(!too_broad("<winDocuments>/My Games/*") && !too_broad("<root>/userdata/<storeUserId>/1/remote"));
        let _ = std::fs::remove_dir_all(tmp);
    }
}
