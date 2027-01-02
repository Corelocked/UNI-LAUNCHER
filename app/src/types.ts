// Mirrors the serde view models in crates/core and app/src-tauri.

export type PlatformId =
  | "steam"
  | "riot"
  | "epic"
  | "xbox"
  | "minecraft"
  | "curseforge"
  | "oneclient"
  | "modrinth"
  | "prism"
  | "multimc"
  | "atlauncher"
  | "gdlauncher"
  | "ftb"
  | "technic"
  | "gog"
  | "ea"
  | "ubisoft"
  | "battlenet"
  | "itch"
  | "amazon"
  | "hoyoplay"
  | "kuro"
  | "gryphline"
  | "infold"
  | "manual";

export type Support = "official" | "local" | "unofficial" | "deep_link" | "none";
export type Tier = "official" | "unofficial";

export interface Capabilities {
  installed_detection: Support;
  launch: Support;
  launch_granularity: "game" | "client_only";
  uninstall: Support;
}

export interface PlatformInfo {
  platform: PlatformId;
  name: string;
  capabilities: Capabilities;
  account_tier: Tier | null;
}

export interface ArtImage {
  path: string;
  version: number;
}

export type GameEdit =
  | { kind: "prefer"; source: number | null }
  | { kind: "progress"; value: string }
  | { kind: "coop"; value: boolean }
  | { kind: "queue"; action: "add" | "remove" | "up" | "down" }
  | { kind: "access"; source: number; value: string | null };

export interface SourceView {
  platform_game_id: string;
  access: string | null;
  installed_at: number | null;
  id: number;
  platform: PlatformId;
  title: string;
  subtitle: string | null;
  installed: boolean;
  owned: boolean;
  install_dir: string | null;
  can_install: boolean;
  can_uninstall: boolean;
  accepts_args: boolean;
  /** Can start without its store's launcher. */
  can_direct: boolean;
  /** The user's choice for this copy; null follows the "launch:direct" setting. */
  launch_direct: boolean | null;
  extra_args: string[];
  exe_override: string | null;
  last_played: number | null;
  /** Reconciled: platform-reported total + tracked time it doesn't include yet. */
  playtime_secs: number | null;
  reported_secs: number | null;
  tracked_secs: number;
  sessions: number;
  /** A pending or running update of this installed copy (from the launcher, or found online). */
  update: UpdateState | null;
}

export interface UpdateState {
  status: "available" | "downloading" | "paused";
  downloaded: number | null;
  total: number | null;
  /** The version the update brings, when known. */
  version?: string;
  /** Present when the launcher can be opened at this update (the Update button works). */
  open?: unknown;
  /** This app can download and install the update itself. */
  in_app?: boolean;
}

/** A game update this app is installing (updates://jobs). */
export interface UpdateJob {
  source_id: number;
  title: string;
  phase: "preparing" | "downloading" | "waiting_for_game" | "installing" | "paused" | "failed";
  version: string | null;
  downloaded: number;
  total: number;
  /** Bytes per second. */
  speed: number;
  error: string | null;
}

export interface UpdatePlan {
  from: string;
  to: string;
  download_bytes: number;
  disk_bytes: number;
  /** An interrupted install only has to be finished. */
  finish_only: boolean;
}

export interface GameView {
  preferred_source: number | null;
  progress: string;
  finished_at: number | null;
  queue_position: number | null;
  local_coop: boolean;
  id: number;
  title: string;
  sort_title: string;
  favorite: boolean;
  hidden: boolean;
  presence_hidden: boolean;
  installed: boolean;
  last_played: number | null;
  playtime_secs: number | null;
  collections: number[];
  cover: ArtImage | null;
  hero: ArtImage | null;
  logo: ArtImage | null;
  /** Slots the user replaced, with the picked image's size. */
  custom_art: { kind: ArtKind; width: number; height: number }[];
  sources: SourceView[];
}

export type ArtKind = "cover" | "hero" | "logo";

export interface ArtCandidate {
  url: string;
  thumb: string;
  source: string;
  width: number | null;
  height: number | null;
  label: string | null;
}

export interface PlatformScan {
  platform: PlatformId;
  client_found: boolean;
  installed: number;
  error: string | null;
  warnings: string[];
}

export interface CollectionView {
  id: number;
  name: string;
  count: number;
}

export interface AccountView {
  id: number;
  platform: PlatformId;
  account_id: string;
  display_name: string | null;
  linked_at: number;
  last_sync: number | null;
  last_error: string | null;
  owned_count: number;
}

export interface AccountSyncReport {
  platform: PlatformId;
  account_id: string;
  owned: number;
  error: string | null;
}

export interface LocalSteamAccount {
  steam_id: string;
  persona_name: string | null;
  most_recent: boolean;
}

export type LinkRequest =
  | { kind: "steam_web_api"; steam_id: string; api_key: string }
  | { kind: "epic_auth_code"; code: string };

// ---------- play activity ----------

export interface LiveSession {
  source_id: number;
  game_id: number;
  title: string;
  platform: PlatformId;
  started_at: number;
  presence_hidden: boolean;
}

export interface SessionView {
  id: number;
  game_id: number;
  source_id: number;
  title: string;
  platform: PlatformId;
  started_at: number;
  ended_at: number;
  active_secs: number;
  idle_secs: number;
  open: boolean;
}

export interface Stats {
  range_days: number | null;
  total_secs: number;
  tracked_secs: number;
  idle_secs: number;
  sessions: number;
  games_played: number;
  current_streak: number;
  longest_streak: number;
  daily: { day: string; secs: number }[];
  by_platform: { platform: PlatformId; secs: number }[];
  top_games: { game_id: number; title: string; secs: number; sessions: number }[];
}

export type DiscordStatus =
  | { state: "off" }
  | { state: "idle" }
  | { state: "connected"; user: string | null }
  | { state: "error"; message: string };

export interface DiscordState {
  status: DiscordStatus;
  enabled: boolean;
  stealth: boolean;
}

// ---------- themes ----------

export type WindowEffect = "none" | "mica" | "acrylic";

export interface Theme {
  format: number;
  id: string;
  name: string;
  author: string | null;
  base: "dark" | "light";
  colors: Record<string, string>;
  typography: { font: string | null; size: number | null };
  shape: { radius: number | null; card_aspect: string | null };
  background: { image: string | null; blur: number; opacity: number };
  window: { effect: WindowEffect };
  css: string | null;
}

export interface ThemeSummary {
  id: string;
  name: string;
  author: string | null;
  builtin: boolean;
  base: "dark" | "light";
  swatch: [string, string, string, string];
}

// ---------- UI ----------

export type SettingsTab = "general" | "accounts" | "appearance" | "activity" | "saves" | "library" | "controller" | "store" | "taskbar";

/** The taskbar that comes along (Smooth), as it is on this PC. */
export interface TaskbarState {
  installed: string | null;
  bundled: string | null;
  running: boolean;
  startup: boolean;
  offered: boolean;
}
export type TaskbarAction = "install" | "start" | "stop" | "settings" | "remove" | "startup_on" | "startup_off" | "offered";
export type SortKey = "recent" | "playtime" | "az";
/** Library tab: "all" | "favorites" | "hidden" | "collection:<id>" */
export type View = string;
/** Top-level page in the title bar. */
export type Page = "home" | "library" | "activity" | "store" | "storage";

export type StoreId = "steam" | "epic";
export type StoreLink =
  | { kind: "steam_app"; appid: number }
  | { kind: "epic_product"; slug: string }
  | { kind: "epic_free_games" };

export interface StorePrice {
  currency: string;
  /** Minor units (cents). */
  original: number;
  final: number;
  discount_percent: number;
  /** Store-formatted prices ("$38.99"), set when `currency` is empty. */
  formatted_final?: string | null;
  formatted_original?: string | null;
}

export interface StoreReview {
  percent_positive: number;
  count: number;
  /** Steam's wording, e.g. "Very Positive". */
  label: string;
}

export interface StoreItemDetails {
  description: string | null;
  tags: string[];
  review: StoreReview | null;
  released: number | null;
  coming_soon: boolean;
  free_to_play: boolean;
}

export interface StoreItem {
  store: StoreId;
  id: string;
  title: string;
  link: StoreLink;
  image_url: string | null;
  /** Local cached image path. */
  image: string | null;
  price: StorePrice | null;
  free_from: number | null;
  free_until: number | null;
  discount_until: number | null;
  details?: StoreItemDetails | null;
}

export type DiscoverSort = "relevance" | "top_sellers" | "newest" | "price_low";
export type DiscoverPrice = "any" | "free" | "on_sale";

export interface DiscoverQuery {
  term: string;
  /** Steam tag ids; results have all of them. */
  tags: number[];
  sort: DiscoverSort;
  price: DiscoverPrice;
  start: number;
}

export interface DiscoverPage {
  items: StoreItem[];
  /** Offset of the next page, when there may be more. */
  next: number | null;
}

export interface Recommendations {
  items: StoreItem[];
  /** Genres the picks are based on, strongest first. */
  tags: string[];
  /** Played games those genres came from. */
  based_on: string[];
}

export interface StoreShelf {
  id: string;
  title: string;
  items: StoreItem[];
}

export interface StoreFeed {
  fetched_at: number;
  free: StoreItem[];
  steam: StoreShelf[];
  epic_included: boolean;
  /** Region the prices are for, e.g. "PH". */
  country: string | null;
  errors: string[];
}
export type LayoutMode = "grid" | "list" | "hero";
export type Density = "compact" | "comfortable" | "spacious";

export interface Layout {
  mode: LayoutMode;
  density: Density;
}

// ---------- save backup ----------

export type BackendConfig =
  | { kind: "local"; path: string }
  | { kind: "webdav"; url: string; username: string }
  | {
      kind: "s3";
      endpoint: string;
      region: string;
      bucket: string;
      prefix: string;
      access_key_id: string;
      path_style: boolean;
    };

export interface NewBackend {
  name: string;
  config: BackendConfig;
  secret: string | null;
  passphrase: string | null;
}

export interface BackendView {
  id: number;
  name: string;
  kind: "local" | "webdav" | "s3";
  location: string;
  encrypted: boolean;
  enabled: boolean;
  last_ok: number | null;
  last_error: string | null;
}

export interface SyncFolder {
  provider: string;
  path: string;
}

export interface ManifestStatus {
  games: number;
  checked_at: number | null;
  updated_at: number | null;
}

export interface SavesOverview {
  manifest: ManifestStatus;
  manifest_refreshing: boolean;
  backends: BackendView[];
  sync_folders: SyncFolder[];
  history_dir: string;
}

export interface SaveLocation {
  template: string;
  resolved: string;
  files: number;
  bytes: number;
  custom: boolean;
}

export interface SavePrefs {
  auto_sync: boolean;
  custom_paths: string[];
  manifest_name: string | null;
}

export interface GameSaves {
  game_id: number;
  manifest_name: string | null;
  matched_by: "manual" | "steam_id" | "title" | "alias" | null;
  manifest_ready: boolean;
  locations: SaveLocation[];
  warnings: string[];
  files: number;
  bytes: number;
  prefs: SavePrefs;
  base: { snapshot_id: string; tree_hash: string; synced_at: number } | null;
  install_known: boolean;
}

export type SnapshotReason = "manual" | "auto" | "pre_restore";

export interface SnapshotView {
  backend_id: number;
  backend_name: string;
  id: string;
  created_at: number;
  machine: string;
  reason: SnapshotReason;
  files: number;
  size: number;
  archive_size: number;
  tree_hash: string;
}

export interface SnapshotList {
  items: SnapshotView[];
  local_tree: string | null;
  errors: { backend_id: number; name: string; error: string }[];
}

export interface BackupReport {
  snapshot_id: string | null;
  skipped: string | null;
  uploaded: number;
  errors: { backend_id: number; name: string; error: string }[];
}

export interface RestoreReport {
  files: number;
  bytes: number;
  skipped: string[];
  safety_snapshot: string | null;
}

export interface SaveConflict {
  source_id: number;
  game_id: number;
  title: string;
  local_modified: number | null;
  local_files: number;
  local_size: number;
  cloud: SnapshotView;
}

export type SaveChoice = "cloud" | "local" | "skip";
