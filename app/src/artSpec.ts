import type { ArtKind } from "./types";

/**
 * Recommended sizes for custom artwork, from how each slot is drawn.
 * The backend stores at most: hero 3200 px wide, cover 400 px, logo 960 px
 * (`crates/artwork/src/process.rs`); larger uploads are scaled down.
 */
export interface ArtSlotSpec {
  kind: ArtKind;
  label: string;
  /** Width / height the slot is designed for; null = any shape. */
  ratio: number | null;
  ratioLabel: string;
  best: [number, number];
  min: [number, number];
  usedFor: string;
  tip: string;
}

export const ART_SLOTS: ArtSlotSpec[] = [
  {
    kind: "hero",
    label: "Landscape",
    ratio: 16 / 9,
    ratioLabel: "16:9",
    best: [3200, 1800],
    min: [1920, 1080],
    usedFor: "Game tiles, the Home background, banners",
    tip: "Keep the subject near the centre: tiles and banners crop the top and bottom.",
  },
  {
    kind: "cover",
    label: "Cover",
    ratio: 2 / 3,
    ratioLabel: "2:3 portrait",
    best: [600, 900],
    min: [400, 600],
    usedFor: "The Covers layout in the Library",
    tip: "Box-art style, like Steam's 600 × 900 library capsules.",
  },
  {
    kind: "logo",
    label: "Logo",
    ratio: null,
    ratioLabel: "wide, transparent",
    best: [1280, 400],
    min: [640, 200],
    usedFor: "The game title on Home",
    tip: "Use a PNG or WebP with a transparent background.",
  },
];

/** Problems with a picked image, worded for the user (empty = fine). */
export function artWarnings(spec: ArtSlotSpec, width: number, height: number): string[] {
  const out: string[] = [];
  if (width < spec.min[0] || height < spec.min[1]) {
    out.push(`${width} × ${height} is smaller than the minimum ${spec.min[0]} × ${spec.min[1]} and may look blurry.`);
  }
  if (spec.ratio && Math.abs(width / height / spec.ratio - 1) > 0.08) {
    out.push(`Not ${spec.ratioLabel}: parts of the image will be cropped.`);
  }
  return out;
}
