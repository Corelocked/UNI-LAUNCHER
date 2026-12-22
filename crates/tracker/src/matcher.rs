//! Maps running processes to library sources.

use crate::procs::{Proc, normalize};
use std::collections::HashMap;
use ugl_core::library::TrackTarget;

/// Helpers that live in game folders but don't mean "playing": crash
/// reporters, installers, redistributables, anti-cheat bootstrappers.
fn is_helper(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    const CONTAINS: &[&str] = &[
        "crashhandler",
        "crashreport",
        "crashpad",
        "crash_reporter",
        "redist",
        "vcredist",
        "dxsetup",
        "dotnetfx",
        "prereq",
        "easyanticheat",
        "battleye",
        "setup",
        "installer",
        "updater",
        "uninst",
    ];
    n.starts_with("unins") || CONTAINS.iter().any(|c| n.contains(c))
}

#[derive(Default)]
pub struct Matcher {
    /// (normalized dir with trailing '/', source); longest first.
    dirs: Vec<(String, i64)>,
    exes: HashMap<String, i64>,
    names: HashMap<String, i64>,
    jvm_dirs: HashMap<String, i64>,
    jvm_fallback: Option<i64>,
}

impl Matcher {
    pub fn new(targets: &[TrackTarget]) -> Self {
        let mut m = Matcher::default();
        for t in targets {
            let h = &t.hints;
            for d in &h.dirs {
                let n = normalize(&d.to_string_lossy());
                if !n.is_empty() {
                    m.dirs.push((format!("{n}/"), t.source_id));
                }
            }
            for e in &h.exes {
                m.exes.insert(normalize(&e.to_string_lossy()), t.source_id);
            }
            for n in &h.names {
                m.names.insert(n.to_ascii_lowercase(), t.source_id);
            }
            for d in &h.jvm_game_dirs {
                m.jvm_dirs.insert(normalize(&d.to_string_lossy()), t.source_id);
            }
            if h.jvm_fallback && m.jvm_fallback.is_none() {
                m.jvm_fallback = Some(t.source_id);
            }
        }
        // Most specific directory first, so nested installs resolve correctly.
        m.dirs.sort_by_key(|d| std::cmp::Reverse(d.0.len()));
        m
    }

    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty()
            && self.exes.is_empty()
            && self.names.is_empty()
            && self.jvm_dirs.is_empty()
            && self.jvm_fallback.is_none()
    }

    pub fn source_for(&self, p: &Proc) -> Option<i64> {
        // JVMs are shared by many games and launchers: only identify them by
        // their arguments, never by where the JRE happens to live.
        if let Some(jvm) = &p.jvm {
            if let Some(id) = jvm.game_dir.as_ref().and_then(|d| self.jvm_dirs.get(d)) {
                return Some(*id);
            }
            return if jvm.minecraft { self.jvm_fallback } else { None };
        }
        if is_helper(&p.name) {
            return None;
        }
        match &p.path {
            Some(path) => self
                .exes
                .get(path)
                .copied()
                .or_else(|| self.dirs.iter().find(|(dir, _)| path.starts_with(dir.as_str())).map(|(_, id)| *id)),
            // Path hidden by the OS: fall back to the executable name.
            None => self.names.get(&p.name.to_ascii_lowercase()).copied(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::JvmInfo;
    use ugl_core::ProcessHints;

    fn target(id: i64, f: impl FnOnce(&mut ProcessHints)) -> TrackTarget {
        let mut hints = ProcessHints::default();
        f(&mut hints);
        TrackTarget { source_id: id, hints }
    }

    fn proc(name: &str, path: Option<&str>) -> Proc {
        Proc { pid: 1, name: name.into(), path: path.map(normalize), jvm: None }
    }

    #[test]
    fn matches_by_dir_exe_and_name() {
        let m = Matcher::new(&[
            target(1, |h| h.dirs.push(r"D:\steam\steamapps\common\Hades".into())),
            target(2, |h| h.dirs.push(r"D:\steam\steamapps\common\Hades\Mods\Big".into())),
            target(3, |h| h.exes.push(r"C:\Tools\game.exe".into())),
            target(4, |h| h.names.push("VALORANT-Win64-Shipping.exe".into())),
        ]);
        assert_eq!(m.source_for(&proc("Hades.exe", Some(r"D:\Steam\steamapps\common\Hades\x64\Hades.exe"))), Some(1));
        assert_eq!(m.source_for(&proc("b.exe", Some(r"D:\steam\steamapps\common\Hades\Mods\Big\b.exe"))), Some(2));
        assert_eq!(m.source_for(&proc("game.exe", Some(r"c:\tools\GAME.exe"))), Some(3));
        // Sibling folder with a common prefix must not match.
        assert_eq!(m.source_for(&proc("x.exe", Some(r"D:\steam\steamapps\common\Hades II\x.exe"))), None);
        assert_eq!(m.source_for(&proc("VALORANT-Win64-Shipping.exe", None)), Some(4));
        assert_eq!(
            m.source_for(&proc(
                "UnityCrashHandler64.exe",
                Some(r"D:\steam\steamapps\common\Hades\UnityCrashHandler64.exe")
            )),
            None
        );
    }

    #[test]
    fn jvms_match_by_game_dir_then_fallback() {
        let m = Matcher::new(&[
            target(10, |h| h.jvm_fallback = true),
            target(11, |h| h.jvm_game_dirs.push(r"D:\OneClient\clusters\Pack".into())),
            target(12, |h| h.dirs.push(r"C:\Users\me\AppData\Roaming\.minecraft".into())),
        ]);
        let jvm = |dir: Option<&str>, minecraft: bool| Proc {
            pid: 2,
            name: "javaw.exe".into(),
            path: Some(normalize(r"C:\Users\me\AppData\Roaming\.minecraft\runtime\bin\javaw.exe")),
            jvm: Some(JvmInfo { game_dir: dir.map(normalize), minecraft }),
        };
        assert_eq!(m.source_for(&jvm(Some(r"d:\oneclient\clusters\pack"), true)), Some(11));
        assert_eq!(m.source_for(&jvm(Some(r"C:\elsewhere"), true)), Some(10));
        assert_eq!(
            m.source_for(&jvm(None, false)),
            None,
            "non-Minecraft Java apps are ignored, not matched by JRE dir"
        );
    }
}
