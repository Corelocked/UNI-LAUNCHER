//! Battle.net connector.
//!
//! * Installs: Battle.net registers each game in Windows' installed-apps list
//!   with an uninstall command like `"...\Battle.net\Agent\Blizzard
//!   Uninstaller.exe" --lang=enUS --uid=prometheus --displayname="Overwatch"`.
//!   The `--uid` identifies the product; `InstallLocation` is its folder.
//! * Launch: `Battle.net.exe --exec="launch <code>"`, the documented command
//!   Blizzard's own shortcuts use. Products whose code we don't know open the
//!   Battle.net app instead (the user presses Play there).
//! * Uninstall: the registered uninstall command (Blizzard's own uninstaller).
//!
//! `Agent\product.db` (protobuf) is deliberately not parsed: the registry has
//! everything needed and its format is stable.

use std::path::{Path, PathBuf};
use ugl_core::connector::{Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support};
use ugl_core::util::{UninstallEntry, split_command_line};
use ugl_core::{DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct BattlenetConnector {
    /// Override for the installed-apps list (tests).
    pub entries: Option<Vec<UninstallEntry>>,
    /// Override for `Battle.net.exe` (tests).
    pub client: Option<PathBuf>,
}

impl PlatformConnector for BattlenetConnector {
    fn id(&self) -> PlatformId {
        PlatformId::Battlenet
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Official,
            launch_granularity: LaunchGranularity::Game,
            uninstall: Support::Official,
        }
    }

    fn client_app(&self) -> Option<ClientApp> {
        self.client_exe().map(ClientApp::Exe)
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(client) = self.client_exe() else {
            return Ok(Discovery::default());
        };
        let entries = self.entries.clone().unwrap_or_else(ugl_core::util::uninstall_entries);
        let mut discovery = Discovery { client_found: true, ..Default::default() };
        discovery.games = entries.iter().filter_map(|e| entry_game(e, &client)).collect();
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title));
        discovery.games.dedup_by(|a, b| a.platform_game_id == b.platform_game_id);
        Ok(discovery)
    }
}

impl BattlenetConnector {
    fn client_exe(&self) -> Option<PathBuf> {
        self.client.clone().or_else(default_client).filter(|p| p.is_file())
    }
}

fn entry_game(entry: &UninstallEntry, client: &Path) -> Option<DiscoveredGame> {
    let uninstall = entry.uninstall_string.as_deref()?;
    let args = split_command_line(uninstall);
    let program = args.first()?;
    if !program.to_ascii_lowercase().ends_with("blizzard uninstaller.exe") {
        return None;
    }
    let uid = args.iter().find_map(|a| a.strip_prefix("--uid="))?.to_ascii_lowercase();
    // The client registers itself the same way.
    if uid.starts_with("battle.net") || uid == "bna" {
        return None;
    }
    let install = entry.install_location.clone().filter(|p| p.is_dir())?;
    let title = entry
        .display_name
        .clone()
        .or_else(|| args.iter().find_map(|a| a.strip_prefix("--displayname=")).map(str::to_string))?;

    let launch = match launch_code(&uid) {
        Some(code) => LaunchSpec::exec(client, [format!("--exec=launch {code}")]),
        None => LaunchSpec::exec(client, Vec::<String>::new()),
    };
    let mut game = DiscoveredGame::new(uid, title, launch);
    game.install_dir = Some(install);
    game.uninstall = Some(LaunchSpec::exec(program, args[1..].to_vec()));
    Some(game)
}

/// Battle.net's launch code for a product uid. Uids may carry a locale suffix
/// (`wow_enus`), which is ignored.
fn launch_code(uid: &str) -> Option<&'static str> {
    let code = |u: &str| {
        Some(match u {
            "wow" => "WoW",
            "wow_classic" => "WoWC",
            "wow_classic_era" => "WoWC",
            "diablo3" => "D3",
            "fenris" => "Fen",
            "osi" => "OSI",
            "anbs" => "ANBS",
            "prometheus" => "Pro",
            "s2" => "S2",
            "s1" => "S1",
            "hs_beta" => "WTCG",
            "heroes" => "Hero",
            "w3" => "W3",
            "rtro" => "RTRO",
            "wlby" => "WLBY",
            "viper" => "VIPR",
            "odin" => "ODIN",
            "lazarus" => "LAZR",
            "zeus" => "ZEUS",
            "fore" => "FORE",
            "auks" => "AUKS",
            _ => return None,
        })
    };
    code(uid).or_else(|| {
        let (base, suffix) = uid.rsplit_once('_')?;
        (suffix.len() == 4 && suffix.chars().all(|c| c.is_ascii_alphabetic())).then_some(())?;
        code(base)
    })
}

fn default_client() -> Option<PathBuf> {
    let from_env = std::env::var_os("ProgramFiles(x86)")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(|p| PathBuf::from(p).join(r"Battle.net\Battle.net.exe"))
        .filter(|p| p.is_file());
    from_env.or_else(|| {
        // The protocol handler may be the small "Battle.net Launcher.exe" next to it.
        let handler = ugl_core::util::protocol_handler_exe("battlenet")?;
        let main = handler.with_file_name("Battle.net.exe");
        Some(if main.is_file() { main } else { handler })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_blizzard_uninstall_entries() {
        let dir = std::env::temp_dir().join(format!("ugl-battlenet-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let client = PathBuf::from(r"C:\Battle.net\Battle.net.exe");
        let entry = |uid: &str, name: &str| UninstallEntry {
            key: name.into(),
            display_name: Some(name.into()),
            install_location: Some(dir.clone()),
            uninstall_string: Some(format!(
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --lang=enUS --uid={uid} --displayname="{name}""#
            )),
            ..Default::default()
        };
        let wow = entry_game(&entry("wow_enus", "World of Warcraft"), &client).unwrap();
        let unknown = entry_game(&entry("newgame", "New Game"), &client).unwrap();
        let other = entry_game(
            &UninstallEntry { uninstall_string: Some(r#""C:\x\unins000.exe""#.into()), ..entry("x", "Other") },
            &client,
        );
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(wow.platform_game_id, "wow_enus");
        assert_eq!(wow.launch, LaunchSpec::exec(&client, ["--exec=launch WoW"]));
        let Some(LaunchSpec::Exec { args, .. }) = &wow.uninstall else { panic!() };
        assert_eq!(args, &["--lang=enUS", "--uid=wow_enus", "--displayname=World of Warcraft"]);
        assert_eq!(unknown.launch, LaunchSpec::exec(&client, Vec::<String>::new()));
        assert!(other.is_none());
    }

    #[test]
    fn launch_codes() {
        assert_eq!(launch_code("prometheus"), Some("Pro"));
        assert_eq!(launch_code("s2_dede"), Some("S2"));
        assert_eq!(launch_code("wow_classic"), Some("WoWC"));
        assert_eq!(launch_code("mystery"), None);
    }
}
