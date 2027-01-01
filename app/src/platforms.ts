import type { PlatformId } from "./types";

export interface PlatformStyle {
  name: string;
  /** Short monogram shown in the badge. Swap for official logo assets later. */
  mark: string;
  bg: string;
  fg: string;
  /** Distinct accent color used in charts and storage drive breakdown bars. */
  color: string;
}

export const PLATFORMS: Record<PlatformId, PlatformStyle> = {
  steam: { name: "Steam", mark: "S", bg: "#1b2838", fg: "#66c0f4", color: "#3b82f6" },
  riot: { name: "Riot Games", mark: "R", bg: "#d13639", fg: "#ffffff", color: "#ef4444" },
  epic: { name: "Epic Games", mark: "E", bg: "#2a2a2a", fg: "#ffffff", color: "#94a3b8" },
  xbox: { name: "Xbox", mark: "X", bg: "#107c10", fg: "#ffffff", color: "#22c55e" },
  minecraft: { name: "Minecraft", mark: "MC", bg: "#5b8731", fg: "#ffffff", color: "#65a30d" },
  curseforge: { name: "CurseForge", mark: "CF", bg: "#f16436", fg: "#ffffff", color: "#f97316" },
  oneclient: { name: "OneClient", mark: "OC", bg: "#3a5bd9", fg: "#ffffff", color: "#6366f1" },
  modrinth: { name: "Modrinth App", mark: "MR", bg: "#1bd96a", fg: "#0b1a10", color: "#1bd96a" },
  prism: { name: "Prism Launcher", mark: "PL", bg: "#2f3b52", fg: "#9be37a", color: "#84cc16" },
  multimc: { name: "MultiMC", mark: "MM", bg: "#3c6e3c", fg: "#ffffff", color: "#4d7c0f" },
  atlauncher: { name: "ATLauncher", mark: "AT", bg: "#0f6e84", fg: "#ffffff", color: "#0891b2" },
  gdlauncher: { name: "GDLauncher", mark: "GD", bg: "#1d3557", fg: "#8ecbff", color: "#2563eb" },
  ftb: { name: "FTB App", mark: "FTB", bg: "#22252b", fg: "#f2f2f2", color: "#dc2626" },
  technic: { name: "Technic", mark: "T", bg: "#1f2a33", fg: "#ffffff", color: "#b45309" },
  gog: { name: "GOG", mark: "G", bg: "#7b2d8e", fg: "#ffffff", color: "#a855f7" },
  ea: { name: "EA app", mark: "EA", bg: "#ff4747", fg: "#ffffff", color: "#fb7185" },
  ubisoft: { name: "Ubisoft Connect", mark: "U", bg: "#0062e6", fg: "#ffffff", color: "#0ea5e9" },
  battlenet: { name: "Battle.net", mark: "B", bg: "#148eff", fg: "#ffffff", color: "#38bdf8" },
  itch: { name: "itch.io", mark: "it", bg: "#fa5c5c", fg: "#ffffff", color: "#ec4899" },
  amazon: { name: "Amazon Games", mark: "A", bg: "#232f3e", fg: "#ff9900", color: "#f59e0b" },
  hoyoplay: { name: "HoYoPlay", mark: "HY", bg: "#0f1a2e", fg: "#ffd479", color: "#eab308" },
  kuro: { name: "Kuro Games", mark: "K", bg: "#14161c", fg: "#e8d9a8", color: "#14b8a6" },
  gryphline: { name: "Gryphline", mark: "GL", bg: "#1c1c1c", fg: "#f2e500", color: "#d946ef" },
  infold: { name: "Infold Games", mark: "IF", bg: "#f6c6d8", fg: "#7a2e4c", color: "#c4b5fd" },
  manual: { name: "Manual", mark: "+", bg: "#4b5563", fg: "#ffffff", color: "#6b7280" },
};

export const PLATFORM_ORDER: PlatformId[] = [
  "steam",
  "epic",
  "xbox",
  "gog",
  "ea",
  "ubisoft",
  "battlenet",
  "riot",
  "amazon",
  "hoyoplay",
  "kuro",
  "gryphline",
  "infold",
  "itch",
  "minecraft",
  "curseforge",
  "oneclient",
  "modrinth",
  "prism",
  "multimc",
  "atlauncher",
  "gdlauncher",
  "ftb",
  "technic",
  "manual",
];
