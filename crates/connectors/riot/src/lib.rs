//! Riot Games connector.
//!
//! Reads `%ProgramData%\Riot Games\Metadata\<product>.<patchline>\*.product_settings.yaml`
//! and launches through `RiotClientServices.exe --launch-product=... --launch-patchline=...`,
//! the same command Riot's own desktop shortcuts use.
//!
//! Anti-cheat safety: this connector only reads Riot's metadata files and
//! starts the official client. It never touches game processes, game files or
//! Vanguard.

use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use ugl_core::connector::{
    Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support, WatchDir,
};
use ugl_core::{ArtHints, ArtRef, DiscoveredGame, LaunchSpec, PlatformId, Result};

#[derive(Debug, Default)]
pub struct RiotConnector {
    /// Override for `%ProgramData%\Riot Games` (tests).
    pub data_root: Option<PathBuf>,
}

impl PlatformConnector for RiotConnector {
    fn client_app(&self) -> Option<ClientApp> {
        ugl_core::util::protocol_handler_exe("riotclient")
            .or_else(|| default_root().and_then(|r| client_path(&r)))
            .filter(|p| p.is_file())
            .map(ClientApp::Exe)
    }

    fn id(&self) -> PlatformId {
        PlatformId::Riot
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Official,
            launch_granularity: LaunchGranularity::Game,
            uninstall: Support::Official,
        }
    }

    fn watch_dirs(&self) -> Vec<WatchDir> {
        // One folder per installed product under Metadata.
        self.data_root
            .clone()
            .or_else(default_root)
            .map(|r| r.join("Metadata"))
            .filter(|d| d.is_dir())
            .map(|d| WatchDir::new(d, &[]))
            .into_iter()
            .collect()
    }

    fn discover_installed(&self) -> Result<Discovery> {
        let Some(root) = self.data_root.clone().or_else(default_root).filter(|r| r.is_dir()) else {
            return Ok(Discovery::default());
        };
        let mut discovery = Discovery::default();
        let Some(client) = client_path(&root).filter(|p| p.is_file()) else {
            // Product metadata without the client means a broken or partial install.
            return Ok(discovery);
        };
        discovery.client_found = true;

        let Ok(entries) = std::fs::read_dir(root.join("Metadata")) else {
            return Ok(discovery);
        };
        for entry in entries.flatten() {
            let dir_name = entry.file_name().to_string_lossy().into_owned();
            let Some((product, patchline)) = dir_name.split_once('.') else {
                continue;
            };
            // Skip the client itself and sub-entries like "league_of_legends.live.game_patch".
            if product.eq_ignore_ascii_case("riot_client") || patchline.contains('.') {
                continue;
            }
            let settings_file = entry.path().join(format!("{dir_name}.product_settings.yaml"));
            let Ok(text) = std::fs::read_to_string(&settings_file) else {
                continue;
            };
            let settings = top_level_yaml(&text);
            let Some(install) = settings.get("product_install_full_path").map(PathBuf::from) else {
                continue;
            };
            if !install.is_dir() {
                continue;
            }
            discovery.games.push(product_game(&client, product, patchline, install, settings.get("shortcut_name")));
        }
        discovery.games.sort_by(|a, b| a.platform_game_id.cmp(&b.platform_game_id));
        Ok(discovery)
    }
}

/// Official site per Riot product id.
fn official_page(product: &str) -> Option<&'static str> {
    Some(match product.to_ascii_lowercase().as_str() {
        "teamfighttactics" => "https://teamfighttactics.leagueoflegends.com/en-us/",
        "league_of_legends" => "https://www.leagueoflegends.com/en-us/",
        "valorant" => "https://playvalorant.com/en-us/",
        "bacon" => "https://playruneterra.com/en-us/",
        "lion" => "https://2xko.riotgames.com/en-us/",
        _ => return None,
    })
}

fn product_game(
    client: &Path,
    product: &str,
    patchline: &str,
    install: PathBuf,
    shortcut: Option<&String>,
) -> DiscoveredGame {
    let base = product_title(product, shortcut);
    let live = patchline.eq_ignore_ascii_case("live");
    let title = if live { base } else { format!("{base} ({})", patchline.to_uppercase()) };
    let launch =
        LaunchSpec::exec(client, [format!("--launch-product={product}"), format!("--launch-patchline={patchline}")]);
    let mut game = DiscoveredGame::new(format!("{product}.{patchline}"), title, launch);
    // The game folder identifies it; the executable name is a fallback for when
    // Vanguard hides a protected process's path. Names only, never memory.
    game.process.dirs.push(install.clone());
    game.process.names = process_names(product).iter().map(|s| s.to_string()).collect();
    game.install_dir = Some(install);
    game.uninstall = Some(LaunchSpec::exec(
        client,
        [format!("--uninstall-product={product}"), format!("--uninstall-patchline={patchline}")],
    ));
    if !live {
        game.subtitle = Some(format!("{} patchline", patchline.to_uppercase()));
    }
    // Riot keeps no artwork locally; the game's official site shares its key art.
    if let Some(page) = official_page(product) {
        let art = vec![ArtRef::PageImage { page: page.into() }];
        game.art = ArtHints { cover: art.clone(), hero: art, logo: Vec::new() };
    }
    game
}

/// Game executables per product (the Riot Client itself never counts as playing).
fn process_names(product: &str) -> &'static [&'static str] {
    match product {
        "league_of_legends" | "teamfighttactics" => &["League of Legends.exe", "LeagueClient.exe"],
        "valorant" => &["VALORANT-Win64-Shipping.exe"],
        "bacon" => &["LoR.exe"],
        _ => &[],
    }
}

fn product_title(product: &str, shortcut: Option<&String>) -> String {
    let known = match product {
        "league_of_legends" => Some("League of Legends"),
        "valorant" => Some("VALORANT"),
        "teamfighttactics" => Some("Teamfight Tactics"),
        "bacon" => Some("Legends of Runeterra"),
        "lion" => Some("2XKO"),
        _ => None,
    };
    if let Some(t) = known {
        return t.to_string();
    }
    if let Some(stem) = shortcut.and_then(|s| s.strip_suffix(".lnk")).filter(|s| !s.is_empty()) {
        return stem.to_string();
    }
    product
        .split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Deserialize)]
struct ClientInstalls {
    rc_default: Option<String>,
    rc_live: Option<String>,
    #[serde(default)]
    associated_client: HashMap<String, String>,
}

fn client_path(root: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(root.join("RiotClientInstalls.json")).ok()?;
    let installs: ClientInstalls = serde_json::from_str(&text).ok()?;
    installs
        .rc_default
        .or(installs.rc_live)
        .or_else(|| installs.associated_client.into_values().next())
        .map(PathBuf::from)
}

/// Riot's product settings are flat YAML; we only need top-level scalar keys,
/// so a line reader avoids pulling in a full YAML parser.
fn top_level_yaml(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter(|l| !l.starts_with([' ', '\t', '-', '#']))
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').to_string()))
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

fn default_root() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("Riot Games"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_products_and_skips_subentries() {
        let root = std::env::temp_dir().join(format!("ugl-riot-test-{}", std::process::id()));
        let game_dir = root.join("Games/VALORANT/live");
        let client = root.join("Client/RiotClientServices.exe");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::create_dir_all(client.parent().unwrap()).unwrap();
        std::fs::write(&client, b"").unwrap();
        std::fs::write(root.join("RiotClientInstalls.json"), serde_json::json!({ "rc_default": client }).to_string())
            .unwrap();
        for (dir, path) in [("valorant.live", game_dir.as_path()), ("valorant.live.game_patch", game_dir.as_path())] {
            let meta = root.join("Metadata").join(dir);
            std::fs::create_dir_all(&meta).unwrap();
            std::fs::write(
                meta.join(format!("{dir}.product_settings.yaml")),
                format!(
                    "product_install_full_path: \"{}\"\nlocale_data:\n    x: y\n",
                    path.display().to_string().replace('\\', "/")
                ),
            )
            .unwrap();
        }

        let found = RiotConnector { data_root: Some(root.clone()) }.discover_installed().unwrap();
        std::fs::remove_dir_all(&root).ok();
        assert!(found.client_found);
        assert_eq!(found.games.len(), 1);
        let g = &found.games[0];
        assert_eq!(g.title, "VALORANT");
        assert_eq!(g.platform_game_id, "valorant.live");
        let LaunchSpec::Exec { args, .. } = &g.launch else { panic!() };
        assert_eq!(args, &["--launch-product=valorant", "--launch-patchline=live"]);
    }

    #[test]
    fn titles() {
        assert_eq!(product_title("some_new_game", None), "Some New Game");
        assert_eq!(product_title("x", Some(&"Cool Game.lnk".to_string())), "Cool Game");
    }
}
