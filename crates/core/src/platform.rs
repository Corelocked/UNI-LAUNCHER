use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Where a game copy comes from. Stored in SQLite as the `as_str` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformId {
    Steam,
    Riot,
    Epic,
    Xbox,
    Minecraft,
    Curseforge,
    Oneclient,
    Modrinth,
    Prism,
    Multimc,
    Atlauncher,
    Gdlauncher,
    Ftb,
    Technic,
    Gog,
    Ea,
    Ubisoft,
    Battlenet,
    Itch,
    Amazon,
    Hoyoplay,
    Kuro,
    Gryphline,
    Infold,
    /// User-added executables that no store knows about.
    Manual,
}

impl PlatformId {
    pub const ALL: [PlatformId; 25] = [
        Self::Steam,
        Self::Riot,
        Self::Epic,
        Self::Xbox,
        Self::Minecraft,
        Self::Curseforge,
        Self::Oneclient,
        Self::Modrinth,
        Self::Prism,
        Self::Multimc,
        Self::Atlauncher,
        Self::Gdlauncher,
        Self::Ftb,
        Self::Technic,
        Self::Gog,
        Self::Ea,
        Self::Ubisoft,
        Self::Battlenet,
        Self::Itch,
        Self::Amazon,
        Self::Hoyoplay,
        Self::Kuro,
        Self::Gryphline,
        Self::Infold,
        Self::Manual,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::Riot => "riot",
            Self::Epic => "epic",
            Self::Xbox => "xbox",
            Self::Minecraft => "minecraft",
            Self::Curseforge => "curseforge",
            Self::Oneclient => "oneclient",
            Self::Modrinth => "modrinth",
            Self::Prism => "prism",
            Self::Multimc => "multimc",
            Self::Atlauncher => "atlauncher",
            Self::Gdlauncher => "gdlauncher",
            Self::Ftb => "ftb",
            Self::Technic => "technic",
            Self::Gog => "gog",
            Self::Ea => "ea",
            Self::Ubisoft => "ubisoft",
            Self::Battlenet => "battlenet",
            Self::Itch => "itch",
            Self::Amazon => "amazon",
            Self::Hoyoplay => "hoyoplay",
            Self::Kuro => "kuro",
            Self::Gryphline => "gryphline",
            Self::Infold => "infold",
            Self::Manual => "manual",
        }
    }

    /// Minecraft itself or a launcher of Minecraft instances. Their names are
    /// version or modpack names, so looking them up in a game store finds junk.
    pub const fn is_minecraft(self) -> bool {
        matches!(
            self,
            Self::Minecraft
                | Self::Curseforge
                | Self::Oneclient
                | Self::Modrinth
                | Self::Prism
                | Self::Multimc
                | Self::Atlauncher
                | Self::Gdlauncher
                | Self::Ftb
                | Self::Technic
        )
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Steam => "Steam",
            Self::Riot => "Riot Games",
            Self::Epic => "Epic Games",
            Self::Xbox => "Xbox",
            Self::Minecraft => "Minecraft",
            Self::Curseforge => "CurseForge",
            Self::Oneclient => "OneClient",
            Self::Modrinth => "Modrinth App",
            Self::Prism => "Prism Launcher",
            Self::Multimc => "MultiMC",
            Self::Atlauncher => "ATLauncher",
            Self::Gdlauncher => "GDLauncher",
            Self::Ftb => "FTB App",
            Self::Technic => "Technic",
            Self::Gog => "GOG",
            Self::Ea => "EA app",
            Self::Ubisoft => "Ubisoft Connect",
            Self::Battlenet => "Battle.net",
            Self::Itch => "itch.io",
            Self::Amazon => "Amazon Games",
            Self::Hoyoplay => "HoYoPlay",
            Self::Kuro => "Kuro Games",
            Self::Gryphline => "Gryphline",
            Self::Infold => "Infold Games",
            Self::Manual => "Manual",
        }
    }
}

impl fmt::Display for PlatformId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

impl FromStr for PlatformId {
    type Err = crate::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL.into_iter().find(|p| p.as_str() == s).ok_or_else(|| crate::Error::parse("platform id", s))
    }
}
