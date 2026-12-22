//! Xbox / Microsoft Store (PC Game Pass) connector.
//!
//! Enumerates the current user's packages through the WinRT `PackageManager`
//! (no admin rights needed) and treats a package as a game when its install
//! folder contains `MicrosoftGame.config`, the GDK game manifest every modern
//! Xbox PC title ships. Games are launched by AUMID via `shell:AppsFolder`,
//! which goes through the normal Gaming Services activation path.
//!
//! Known gap: older pure-UWP games without a GDK manifest are not detected.

use ugl_core::connector::{Capabilities, ClientApp, Discovery, LaunchGranularity, PlatformConnector, Support};
use ugl_core::{ArtHints, ArtRef, PlatformId, Result};

/// Package families owned by other connectors (Minecraft has its own connector).
pub const EXCLUDED_FAMILIES: &[&str] = &[
    "Microsoft.4297127D64EC6_8wekyb3d8bbwe", // Minecraft Launcher
    "Microsoft.MinecraftUWP_8wekyb3d8bbwe",  // Minecraft for Windows (Bedrock)
    "Microsoft.MinecraftEducationEdition_8wekyb3d8bbwe",
];

#[derive(Debug, Default)]
pub struct XboxConnector;

impl PlatformConnector for XboxConnector {
    fn client_app(&self) -> Option<ClientApp> {
        // The Xbox app.
        find_package("Microsoft.GamingApp_8wekyb3d8bbwe").map(|p| ClientApp::Packaged { aumid: p.aumid })
    }

    fn id(&self) -> PlatformId {
        PlatformId::Xbox
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            installed_detection: Support::Local,
            launch: Support::Official,
            launch_granularity: LaunchGranularity::Game,
            uninstall: Support::None,
        }
    }

    fn discover_installed(&self) -> Result<Discovery> {
        imp::discover()
    }
}

/// An installed packaged app, as needed by other connectors (e.g. Minecraft).
#[derive(Debug, Clone)]
pub struct InstalledPackage {
    pub install_dir: std::path::PathBuf,
    pub aumid: String,
}

/// Look up a package family for the current user. `None` if not installed
/// (or not on Windows).
pub fn find_package(family_name: &str) -> Option<InstalledPackage> {
    imp::find_package(family_name)
}

#[cfg(windows)]
mod imp {
    use super::EXCLUDED_FAMILIES;
    use std::path::PathBuf;
    use ugl_core::connector::Discovery;
    use ugl_core::{DiscoveredGame, Error, LaunchSpec, Result};
    use windows::ApplicationModel::{Package, PackageSignatureKind};
    use windows::Management::Deployment::PackageManager;
    use windows::core::HSTRING;

    pub fn discover() -> Result<Discovery> {
        let manager = PackageManager::new().map_err(win_err)?;
        // Empty SID = current user. Does not require elevation.
        let packages = manager.FindPackagesByUserSecurityId(&HSTRING::new()).map_err(win_err)?;
        let mut discovery = Discovery { client_found: true, ..Default::default() };
        for package in packages {
            match game_from_package(&package) {
                Ok(Some(game)) => discovery.games.push(game),
                Ok(None) => {}
                Err(e) => tracing::debug!("skipping package: {e}"),
            }
        }
        discovery.games.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(discovery)
    }

    fn game_from_package(package: &Package) -> windows::core::Result<Option<DiscoveredGame>> {
        if package.IsFramework()? || package.IsResourcePackage()? || package.IsBundle()? {
            return Ok(None);
        }
        if package.SignatureKind()? != PackageSignatureKind::Store {
            return Ok(None);
        }
        let family = package.Id()?.FamilyName()?.to_string_lossy();
        if EXCLUDED_FAMILIES.iter().any(|f| f.eq_ignore_ascii_case(&family)) {
            return Ok(None);
        }
        let install = PathBuf::from(package.InstalledPath()?.to_string_lossy());
        if !install.join("MicrosoftGame.config").is_file() {
            return Ok(None);
        }
        // A game package normally has exactly one app-list entry; take the first.
        let entries = package.GetAppListEntries()?;
        let Some(entry) = entries.into_iter().next() else {
            return Ok(None);
        };
        let aumid = entry.AppUserModelId()?.to_string_lossy();
        let title = entry.DisplayInfo().and_then(|d| d.DisplayName()).map(|s| s.to_string_lossy()).ok();
        let title = title.filter(|t| !t.is_empty()).unwrap_or(package.DisplayName()?.to_string_lossy());

        let mut game = DiscoveredGame::new(family, title.clone(), LaunchSpec::PackagedApp { aumid });
        game.art = super::xbox_art(&install, &title);
        game.install_dir = Some(install);
        Ok(Some(game))
    }

    pub fn find_package(family_name: &str) -> Option<super::InstalledPackage> {
        let lookup = || -> windows::core::Result<Option<super::InstalledPackage>> {
            let manager = PackageManager::new()?;
            let packages =
                manager.FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &HSTRING::from(family_name))?;
            for package in packages {
                let Some(entry) = package.GetAppListEntries()?.into_iter().next() else {
                    continue;
                };
                return Ok(Some(super::InstalledPackage {
                    install_dir: PathBuf::from(package.InstalledPath()?.to_string_lossy()),
                    aumid: entry.AppUserModelId()?.to_string_lossy(),
                }));
            }
            Ok(None)
        };
        lookup().unwrap_or_else(|e| {
            tracing::debug!(family_name, "package lookup failed: {e}");
            None
        })
    }

    fn win_err(e: windows::core::Error) -> Error {
        Error::Task(format!("Windows package API: {e}"))
    }
}

/// Extract local artwork referenced by `MicrosoftGame.config` (`SplashScreenImage`,
/// `Square480x480Logo`, `StoreLogo`) as offline fallback after Steam catalog matching.
fn xbox_art(install: &std::path::Path, title: &str) -> ArtHints {
    let mut hints = ArtHints::default();
    let steam_search = ArtRef::SteamTitleSearch { title: title.to_string() };
    hints.cover.push(steam_search.clone());
    hints.hero.push(steam_search.clone());
    hints.logo.push(steam_search);

    let Ok(xml) = std::fs::read_to_string(install.join("MicrosoftGame.config")) else {
        return hints;
    };
    let resolve = |attr: &str| {
        xml_attr(&xml, attr)
            .map(|rel| install.join(rel.replace('\\', std::path::MAIN_SEPARATOR_STR)))
            .filter(|p| p.is_file())
            .map(|path| ArtRef::File { path })
    };
    if let Some(splash) = resolve("SplashScreenImage") {
        hints.hero.push(splash);
    }
    for attr in ["Square480x480Logo", "StoreLogo", "Square150x150Logo"] {
        if let Some(img) = resolve(attr) {
            hints.cover.push(img.clone());
            if hints.hero.len() == 1 {
                hints.hero.push(img);
            }
        }
    }
    hints
}

fn xml_attr<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = xml.find(&needle)? + needle.len();
    let end = xml[start..].find('"')?;
    let val = xml[start..start + end].trim();
    (!val.is_empty()).then_some(val)
}

#[cfg(not(windows))]
mod imp {
    use ugl_core::Result;
    use ugl_core::connector::Discovery;

    pub fn discover() -> Result<Discovery> {
        Ok(Discovery::default())
    }

    pub fn find_package(_family_name: &str) -> Option<super::InstalledPackage> {
        None
    }
}
