import type { PlatformId } from "./types";

export interface PlatformStyle {
  name: string;
  /** Short monogram shown in the badge. Swap for official logo assets later. */
  mark: string;
  bg: string;
  fg: string;
}

export const PLATFORMS: Record<PlatformId, PlatformStyle> = {
  steam: { name: "Steam", mark: "S", bg: "#1b2838", fg: "#66c0f4" },
  riot: { name: "Riot Games", mark: "R", bg: "#d13639", fg: "#ffffff" },
  epic: { name: "Epic Games", mark: "E", bg: "#2a2a2a", fg: "#ffffff" },
  xbox: { name: "Xbox", mark: "X", bg: "#107c10", fg: "#ffffff" },
  minecraft: { name: "Minecraft", mark: "MC", bg: "#5b8731", fg: "#ffffff" },
  curseforge: { name: "CurseForge", mark: "CF", bg: "#f16436", fg: "#ffffff" },
  oneclient: { name: "OneClient", mark: "OC", bg: "#3a5bd9", fg: "#ffffff" },
  manual: { name: "Manual", mark: "+", bg: "#4b5563", fg: "#ffffff" },
};

export const PLATFORM_ORDER: PlatformId[] = [
  "steam",
  "epic",
  "xbox",
  "riot",
  "minecraft",
  "curseforge",
  "oneclient",
  "manual",
];
