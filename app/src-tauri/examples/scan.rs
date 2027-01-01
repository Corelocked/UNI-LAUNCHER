//! Headless discovery check: runs every connector against this machine and
//! prints what it finds, without touching the app database.
//!
//! cargo run -p ugl-app --example scan

use std::sync::Arc;
use std::time::Instant;
use ugl_core::PlatformConnector;

fn main() {
    let connectors: Vec<Arc<dyn PlatformConnector>> = vec![
        Arc::new(ugl_steam::SteamConnector::default()),
        Arc::new(ugl_riot::RiotConnector::default()),
        Arc::new(ugl_epic::EpicConnector::default()),
        Arc::new(ugl_xbox::XboxConnector),
        Arc::new(ugl_minecraft::MinecraftConnector::default()),
        Arc::new(ugl_curseforge::CurseForgeConnector::default()),
        Arc::new(ugl_oneclient::OneClientConnector::default()),
        Arc::new(ugl_minecraft_clients::ModrinthConnector::default()),
        Arc::new(ugl_minecraft_clients::PrismConnector::default()),
        Arc::new(ugl_minecraft_clients::MultimcConnector::default()),
        Arc::new(ugl_minecraft_clients::AtlauncherConnector::default()),
        Arc::new(ugl_minecraft_clients::GdlauncherConnector::default()),
        Arc::new(ugl_minecraft_clients::FtbConnector::default()),
        Arc::new(ugl_minecraft_clients::TechnicConnector::default()),
        Arc::new(ugl_gog::GogConnector::default()),
        Arc::new(ugl_ea::EaConnector::default()),
        Arc::new(ugl_ubisoft::UbisoftConnector::default()),
        Arc::new(ugl_battlenet::BattlenetConnector::default()),
        Arc::new(ugl_itch::ItchConnector::default()),
        Arc::new(ugl_amazon::AmazonConnector::default()),
        Arc::new(ugl_hoyoplay::HoyoplayConnector::default()),
        Arc::new(ugl_kuro::KuroConnector::default()),
        Arc::new(ugl_gryphline::GryphlineConnector::default()),
        Arc::new(ugl_infold::InfoldConnector::default()),
    ];
    let total = Instant::now();
    for c in connectors {
        let started = Instant::now();
        match c.discover_installed() {
            Ok(d) => {
                println!(
                    "\n== {} (client found: {}, {} games, {:?})",
                    c.id(),
                    d.client_found,
                    d.games.len(),
                    started.elapsed()
                );
                if let Some(owned) = &d.owned {
                    println!("  {} owned", owned.len());
                }
                for g in &d.games {
                    println!(
                        "  {:<42} {:<40} {}{}",
                        g.title,
                        g.subtitle.as_deref().unwrap_or(""),
                        serde_json::to_string(&g.launch).unwrap(),
                        if g.direct.is_some() { " [direct]" } else { "" }
                    );
                }
                for w in &d.warnings {
                    println!("  ! {w}");
                }
            }
            Err(e) => println!("\n== {} FAILED: {e}", c.id()),
        }
    }
    println!("\ntotal {:?}", total.elapsed());
}
