import type { PlatformId, UpdateState } from "./types";

const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });

export function relativeTime(unixSecs: number | null): string {
  if (!unixSecs) return "Never";
  const diff = unixSecs - Date.now() / 1000;
  const abs = Math.abs(diff);
  const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ["year", 31536000],
    ["month", 2592000],
    ["week", 604800],
    ["day", 86400],
    ["hour", 3600],
    ["minute", 60],
  ];
  for (const [unit, secs] of units) {
    if (abs >= secs) return rtf.format(Math.round(diff / secs), unit);
  }
  return "Just now";
}

export function duration(secs: number | null): string {
  if (!secs) return "—";
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  if (h === 0 && m === 0) return "<1 min";
  return h > 0 ? `${h} h ${m} min` : `${m} min`;
}

/** Compact form for tiles and bar labels: "1,234 h", "12.5 h", "45 min". */
export function hours(secs: number): string {
  // Floors like duration(), so the two never disagree about the same time.
  if (secs < 60) return secs > 0 ? "<1 min" : "0 min";
  if (secs < 3600) return `${Math.floor(secs / 60)} min`;
  const h = secs / 3600;
  return h >= 100 ? `${Math.round(h).toLocaleString()} h` : `${h.toFixed(1)} h`;
}

/** Live clock for running sessions: "1:05:09". */
export function elapsed(fromUnix: number, nowMs: number): string {
  const s = Math.max(0, Math.floor(nowMs / 1000 - fromUnix));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(sec)}` : `${m}:${pad(sec)}`;
}

const dateTime = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
export function when(unixSecs: number): string {
  return dateTime.format(new Date(unixSecs * 1000));
}

/** Stable pleasant hue per title, used for artwork placeholders until M2 artwork. */
export function titleHue(title: string): number {
  let h = 2166136261;
  for (let i = 0; i < title.length; i++) h = Math.imul(h ^ title.charCodeAt(i), 16777619);
  return Math.abs(h) % 360;
}

export function placeholderArt(title: string): string {
  const hue = titleHue(title);
  return `linear-gradient(155deg, hsl(${hue} 55% 34%), hsl(${(hue + 40) % 360} 60% 16%))`;
}

/** "12 KB", "3.4 MB". */
export function bytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

/** Short status of a game update, e.g. "Updating · 45% of 2.6 GB". */
export function updateLabel(u: {
  status: string;
  downloaded: number | null;
  total: number | null;
  version?: string;
}): string {
  const size = u.total ? ` · ${bytes(u.total)}` : u.version ? ` · ${u.version}` : "";
  if (u.status === "downloading" && u.total && u.downloaded != null) {
    return `Updating · ${Math.floor((u.downloaded / u.total) * 100)}% of ${bytes(u.total)}`;
  }
  if (u.status === "downloading") return "Updating…";
  if (u.status === "paused") return `Update paused${size}`;
  return `Update available${size}`;
}

/** Whether the Update/View button can take the user to this update. */
export function canOpenUpdate(source: { platform: PlatformId; update: UpdateState | null }): boolean {
  return source.platform === "steam" || source.update?.open != null;
}
