//! Process listing. Deliberately minimal and anti-cheat friendly:
//!
//! * the list itself comes from a ToolHelp snapshot (no process handles);
//! * a new process's executable path is read once with a
//!   `PROCESS_QUERY_LIMITED_INFORMATION` handle (what Task Manager uses);
//! * only Java processes get their command line read, also with the limited
//!   right (`ProcessCommandLineInformation`), to tell Minecraft instances apart.
//!
//! Nothing here reads or writes another process's memory.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    /// Executable file name as reported by the OS, e.g. `Hades.exe`.
    pub name: String,
    /// Normalized full executable path (see [`normalize`]); `None` when the OS
    /// refuses to tell (protected processes).
    pub path: Option<String>,
    /// Present for Java processes.
    pub jvm: Option<JvmInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JvmInfo {
    /// Normalized `--gameDir` argument, or the instance folder for Prism
    /// Launcher and MultiMC, which pass the game's arguments over stdin.
    pub game_dir: Option<String>,
    /// Looks like a Minecraft client (vanilla args or a known main class).
    pub minecraft: bool,
}

/// Comparable path form: forward slashes; case-folded on Windows.
pub fn normalize(path: &str) -> String {
    let p = path.trim().trim_end_matches(['/', '\\']).replace('\\', "/");
    if cfg!(windows) { p.to_lowercase() } else { p }
}

pub fn is_jvm(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(n.as_str(), "java.exe" | "javaw.exe" | "java" | "javaw")
}

/// Extract Minecraft details from a JVM command line (already split into arguments).
pub fn jvm_info(args: &[String]) -> JvmInfo {
    let mut info = JvmInfo::default();
    let mut natives = None;
    let mut instance_wrapper = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a.eq_ignore_ascii_case("--gameDir") {
            info.game_dir = it.next().map(|d| normalize(d));
            info.minecraft = true;
        } else if a.starts_with("net.minecraft.")
            || a.contains("minecraft.launcher.brand")
            || a.starts_with("cpw.mods.")
        {
            info.minecraft = true;
        } else if let Some(dir) = a.strip_prefix("-Djava.library.path=") {
            natives = Some(normalize(dir));
        } else if matches!(a.as_str(), "org.prismlauncher.EntryPoint" | "org.multimc.EntryPoint") {
            instance_wrapper = true;
            info.minecraft = true;
        }
    }
    if instance_wrapper && info.game_dir.is_none() {
        info.game_dir = natives.and_then(|n| n.strip_suffix("/natives").map(str::to_string));
    }
    info
}

/// Split a Windows command line into arguments (quotes group, backslashes are literal
/// except before a quote, which is enough for JVM launch lines).
pub fn split_windows_cmdline(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut has = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
                has = true;
            }
            '"' => {
                quoted = !quoted;
                has = true;
            }
            c if c.is_whitespace() && !quoted => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// Running processes, with per-PID details cached so each process is only
/// inspected once (a tick costs one snapshot).
#[derive(Default)]
pub struct ProcessTable {
    cache: HashMap<u32, Proc>,
}

impl ProcessTable {
    pub fn refresh(&mut self) -> impl Iterator<Item = &Proc> {
        let listed = os::list();
        let mut next = HashMap::with_capacity(listed.len());
        for (pid, name) in listed {
            let proc = match self.cache.remove(&pid) {
                // Same PID and name: the same process (PID reuse with an identical name is harmless).
                Some(p) if p.name == name => p,
                _ => {
                    let path = os::exe_path(pid).map(|p| normalize(&p));
                    let jvm = is_jvm(&name).then(|| os::cmdline(pid).map(|a| jvm_info(&a)).unwrap_or_default());
                    Proc { pid, name, path, jvm }
                }
            };
            next.insert(pid, proc);
        }
        self.cache = next;
        self.cache.values()
    }
}

#[cfg(windows)]
mod os {
    use std::ptr::null_mut;
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, UNICODE_STRING};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    fn from_wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle was returned by a successful Open/Create call.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn open_limited(pid: u32) -> Option<Handle> {
        // SAFETY: plain FFI call; a null return means failure.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!h.is_null()).then_some(Handle(h))
    }

    pub fn list() -> Vec<(u32, String)> {
        let mut out = Vec::with_capacity(512);
        // SAFETY: snapshot handle is checked and closed; the entry struct is
        // initialized with its size as the API requires.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let snap = Handle(snap);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap.0, &mut entry) != 0 {
                loop {
                    if entry.th32ProcessID != 0 {
                        out.push((entry.th32ProcessID, from_wide(&entry.szExeFile)));
                    }
                    if Process32NextW(snap.0, &mut entry) == 0 {
                        break;
                    }
                }
            }
        }
        out
    }

    pub fn exe_path(pid: u32) -> Option<String> {
        let h = open_limited(pid)?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: buffer and length describe valid writable memory.
        let ok = unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) };
        (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }

    /// Command line via `ProcessCommandLineInformation` (Windows 8.1+), which only
    /// needs the limited query right; no reads of the target's memory.
    pub fn cmdline(pid: u32) -> Option<Vec<String>> {
        let h = open_limited(pid)?;
        let mut needed = 0u32;
        // SAFETY: a zero-length probe to learn the buffer size.
        unsafe { NtQueryInformationProcess(h.0, ProcessCommandLineInformation, null_mut(), 0, &mut needed) };
        if needed == 0 || needed > 1 << 20 {
            return None;
        }
        // u64 storage keeps the UNICODE_STRING header aligned.
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        // SAFETY: buffer is at least `needed` bytes; on success it starts with a
        // UNICODE_STRING whose Buffer points inside our allocation.
        unsafe {
            let status = NtQueryInformationProcess(
                h.0,
                ProcessCommandLineInformation,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut needed,
            );
            if status < 0 {
                return None;
            }
            let us = &*(buf.as_ptr() as *const UNICODE_STRING);
            if us.Buffer.is_null() {
                return None;
            }
            let wide = std::slice::from_raw_parts(us.Buffer, us.Length as usize / 2);
            Some(super::split_windows_cmdline(&String::from_utf16_lossy(wide)))
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    use std::fs;

    pub fn list() -> Vec<(u32, String)> {
        let Ok(dir) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        dir.flatten()
            .filter_map(|e| {
                let pid: u32 = e.file_name().to_str()?.parse().ok()?;
                let name = fs::read_link(e.path().join("exe"))
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .or_else(|| fs::read_to_string(e.path().join("comm")).ok().map(|s| s.trim().to_string()))?;
                Some((pid, name))
            })
            .collect()
    }

    pub fn exe_path(pid: u32) -> Option<String> {
        fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.to_string_lossy().into_owned())
    }

    pub fn cmdline(pid: u32) -> Option<Vec<String>> {
        let raw = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        Some(
            raw.split(|&b| b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect(),
        )
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod os {
    // Not implemented yet on this OS: the tracker simply sees no processes.
    pub fn list() -> Vec<(u32, String)> {
        Vec::new()
    }
    pub fn exe_path(_pid: u32) -> Option<String> {
        None
    }
    pub fn cmdline(_pid: u32) -> Option<Vec<String>> {
        None
    }
}

/// Whether process listing works on this OS.
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "linux"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_command_lines() {
        let args = split_windows_cmdline(
            r#""C:\Program Files\Java\bin\javaw.exe" -Xmx4G --gameDir "D:\OneClient\clusters\My Pack" --width 854"#,
        );
        assert_eq!(args[0], r"C:\Program Files\Java\bin\javaw.exe");
        assert_eq!(args[3], r"D:\OneClient\clusters\My Pack");
        assert_eq!(args.len(), 6);
    }

    #[test]
    fn reads_minecraft_jvm_args() {
        let args: Vec<String> = [
            "java",
            "-cp",
            "x.jar",
            "net.minecraft.client.main.Main",
            "--gameDir",
            r"C:\Users\Me\AppData\Roaming\.minecraft\",
        ]
        .map(String::from)
        .into();
        let info = jvm_info(&args);
        assert!(info.minecraft);
        assert_eq!(info.game_dir.as_deref(), Some(normalize(r"C:\Users\Me\AppData\Roaming\.minecraft").as_str()));
        assert!(!jvm_info(&["java".into(), "-jar".into(), "server.jar".into()]).minecraft);
    }

    #[test]
    fn finds_the_instance_folder_of_prism_and_multimc() {
        let args = |main: &str| {
            ["javaw.exe", r"-Djava.library.path=D:/Prism/instances/My Pack/natives", "-cp", "NewLaunch.jar", main]
                .map(String::from)
        };
        for main in ["org.prismlauncher.EntryPoint", "org.multimc.EntryPoint"] {
            let info = jvm_info(&args(main));
            assert!(info.minecraft);
            assert_eq!(info.game_dir, Some(normalize(r"D:\Prism\instances\My Pack")));
        }
        assert_eq!(jvm_info(&args("com.example.Main")), JvmInfo::default());
    }

    #[test]
    fn lists_own_process() {
        if !SUPPORTED {
            return;
        }
        let mut table = ProcessTable::default();
        let me = std::process::id();
        let found = table.refresh().find(|p| p.pid == me).cloned().expect("own process listed");
        assert!(found.path.is_some(), "own exe path readable");
    }
}

#[cfg(test)]
mod perf {
    #[test]
    #[ignore = "timing probe; run with --ignored --nocapture"]
    fn snapshot_cost() {
        let mut t = super::ProcessTable::default();
        let start = std::time::Instant::now();
        let (n, with_path) = {
            let v: Vec<_> = t.refresh().collect();
            (v.len(), v.iter().filter(|p| p.path.is_some()).count())
        };
        let first = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..20 {
            let _ = t.refresh().count();
        }
        let steady = start.elapsed() / 20;
        let jvms: Vec<_> = t.refresh().filter(|p| p.jvm.is_some()).map(|p| (p.name.clone(), p.jvm.clone())).collect();
        println!("procs={n} with_path={with_path} first={first:?} steady={steady:?} jvms={jvms:?}");
    }
}
