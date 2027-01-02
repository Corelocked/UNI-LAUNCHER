import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ArtCandidate,
  ArtKind,
  StoreFeed,
  StoreLink,
  DiscoverPage,
  DiscoverQuery,
  Recommendations,
  AccountSyncReport,
  AccountView,
  BackendView,
  BackupReport,
  GameSaves,
  NewBackend,
  RestoreReport,
  SaveChoice,
  SaveConflict,
  SavePrefs,
  SavesOverview,
  SnapshotList,
  ArtImage,
  CollectionView,
  DiscordState,
  LiveSession,
  SessionView,
  Stats,
  GameView,
  GameEdit,
  LinkRequest,
  LocalSteamAccount,
  PlatformId,
  PlatformInfo,
  PlatformScan,
  TaskbarAction,
  TaskbarState,
  Theme,
  ThemeSummary,
  UpdateJob,
  UpdatePlan,
  WindowEffect,
} from "./types";

// Typed wrappers around the Tauri commands in app/src-tauri/src/commands.rs.
export const api = {
  editGame: (id: number, edit: GameEdit) => invoke<void>("game_edit", { id, edit }),
  importTitles: (platform: PlatformId, titles: string, subscription: boolean) =>
    invoke<number>("import_titles", { platform, titles, subscription }),
  retryAccount: (id: number) => invoke<void>("retry_account", { id }),
  storage: () => invoke<{ sizes: Record<number, number>; drives: Record<string, [number, number]> }>("storage_report"),
  startup: (mode?: string) => invoke<string>("startup_mode", { mode }),
  shortcut: (key: string) => invoke<void>("shortcut_set", { key }),
  taskbar: () => invoke<TaskbarState>("taskbar_state"),
  taskbarDo: (action: TaskbarAction) => invoke<TaskbarState>("taskbar_do", { action }),
  takeQuick: () => invoke<boolean>("take_quick"),
  backupLibrary: (path: string) => invoke<number>("library_backup", { path }),
  restoreLibrary: (path: string) => invoke<number>("library_restore", { path }),
  platforms: () => invoke<PlatformInfo[]>("platforms"),
  /** Icons extracted from the installed launchers themselves (nothing bundled). */
  platformIcons: () => invoke<{ platform: PlatformId; path: string; version: number }[]>("platform_icons"),
  list: () => invoke<GameView[]>("library_list"),
  scan: () => invoke<PlatformScan[]>("library_scan"),
  search: (query: string) => invoke<number[]>("library_search", { query }),
  setArt: (gameId: number, kind: ArtKind, path: string) =>
    invoke<[number, number]>("game_art_set", { gameId, kind, path }),
  setArtUrl: (gameId: number, kind: ArtKind, url: string) =>
    invoke<[number, number]>("game_art_set_url", { gameId, kind, url }),
  searchArt: (gameId: number, kind: ArtKind, query?: string) =>
    invoke<ArtCandidate[]>("game_art_search", { gameId, kind, query: query ?? null }),
  refreshGameArt: (gameId: number) => invoke<number>("game_art_refresh", { gameId }),
  refreshAllArt: () => invoke<number>("artwork_refresh_all"),
  resetArt: (gameId: number, kind: ArtKind) => invoke<void>("game_art_reset", { gameId, kind }),
  storeFeed: (force: boolean) => invoke<StoreFeed>("store_feed", { force }),
  storeOpen: (link: StoreLink, browser: boolean) => invoke<void>("store_open", { link, browser }),
  storeDiscover: (query: DiscoverQuery) => invoke<DiscoverPage>("store_discover", { query }),
  storeRecommendations: (force: boolean) => invoke<Recommendations>("store_recommendations", { force }),
  setFavorite: (gameId: number, value: boolean) => invoke<void>("game_set_favorite", { gameId, value }),
  setHidden: (gameId: number, value: boolean) => invoke<void>("game_set_hidden", { gameId, value }),
  addManual: (title: string, exe: string, args: string[]) => invoke<number>("game_add_manual", { title, exe, args }),
  removeManual: (gameId: number) => invoke<void>("game_remove_manual", { gameId }),
  merge: (into: number, from: number) => invoke<void>("game_merge", { into, from }),
  split: (sourceId: number) => invoke<number>("source_split", { sourceId }),
  /** Returns a save conflict instead of launching when the user has to choose. */
  launch: (sourceId: number, choice: SaveChoice | null = null, keepWindow = false) =>
    invoke<SaveConflict | null>("source_launch", { sourceId, choice, keepWindow }),
  uninstall: (sourceId: number) => invoke<void>("source_uninstall", { sourceId }),
  /** Opens the game's own launcher at its update. */
  update: (sourceId: number) => invoke<void>("source_update", { sourceId }),
  updateJobs: () => invoke<UpdateJob[]>("update_jobs"),
  updatePlan: (sourceId: number) => invoke<UpdatePlan>("source_update_plan", { sourceId }),
  updateStart: (sourceId: number) => invoke<void>("source_update_start", { sourceId }),
  updatePause: (sourceId: number) => invoke<void>("source_update_pause", { sourceId }),
  updateDiscard: (sourceId: number) => invoke<void>("source_update_discard", { sourceId }),
  setLaunchVia: (sourceId: number, direct: boolean | null) =>
    invoke<void>("source_set_launch_via", { sourceId, direct }),
  openFolder: (sourceId: number) => invoke<void>("source_open_folder", { sourceId }),
  setOverrides: (sourceId: number, extraArgs: string[], exeOverride: string | null) =>
    invoke<void>("source_set_overrides", { sourceId, extraArgs, exeOverride }),

  collections: () => invoke<CollectionView[]>("collections_list"),
  createCollection: (name: string) => invoke<number>("collection_create", { name }),
  renameCollection: (id: number, name: string) => invoke<void>("collection_rename", { id, name }),
  deleteCollection: (id: number) => invoke<void>("collection_delete", { id }),
  setCollectionMember: (collectionId: number, gameId: number, member: boolean) =>
    invoke<void>("collection_set_member", { collectionId, gameId, member }),

  accounts: () => invoke<AccountView[]>("accounts_list"),
  linkAccount: (platform: PlatformId, request: LinkRequest) =>
    invoke<AccountSyncReport>("account_link", { platform, request }),
  unlinkAccount: (id: number) => invoke<void>("account_unlink", { id }),
  syncAccounts: () => invoke<AccountSyncReport[]>("accounts_sync"),
  steamLocalAccounts: () => invoke<LocalSteamAccount[]>("steam_local_accounts"),
  epicLoginUrl: () => invoke<string>("epic_login_url"),
  openExternal: (url: string) => invoke<void>("open_external", { url }),

  settings: () => invoke<Record<string, unknown>>("settings_all"),
  setSetting: (key: string, value: unknown) => invoke<void>("setting_set", { key, value }),
  sgdbKeyPresent: () => invoke<boolean>("steamgriddb_key_present"),
  sgdbKeySet: (key: string | null) => invoke<void>("steamgriddb_key_set", { key }),

  themes: () => invoke<ThemeSummary[]>("theme_list"),
  theme: (id: string) => invoke<Theme>("theme_get", { id }),
  activeTheme: () => invoke<Theme>("theme_active"),
  setActiveTheme: (id: string) => invoke<Theme>("theme_set_active", { id }),
  previewEffect: (effect: WindowEffect) => invoke<void>("theme_preview_effect", { effect }),
  saveTheme: (theme: Theme) => invoke<Theme>("theme_save", { theme }),
  deleteTheme: (id: string) => invoke<void>("theme_delete", { id }),
  importTheme: (path: string) => invoke<Theme>("theme_import", { path }),
  exportTheme: (id: string, path: string) => invoke<void>("theme_export", { id, path }),
  backgroundFromFile: (path: string) => invoke<string>("theme_background_from_file", { path }),
  openThemesFolder: () => invoke<void>("themes_folder_open"),

  live: () => invoke<LiveSession[]>("activity_live"),
  discordState: () => invoke<DiscordState>("discord_state"),
  setPresenceHidden: (gameId: number, value: boolean) => invoke<void>("game_set_presence_hidden", { gameId, value }),
  stats: (rangeDays: number | null) =>
    invoke<Stats>("stats", { rangeDays, tzOffsetSecs: -new Date().getTimezoneOffset() * 60 }),
  sessions: (limit: number) => invoke<SessionView[]>("sessions_recent", { limit }),
  deleteSession: (id: number) => invoke<void>("session_delete", { id }),
  exportSessions: (path: string, format: "csv" | "json") => invoke<number>("sessions_export", { path, format }),

  savesOverview: () => invoke<SavesOverview>("saves_overview"),
  refreshManifest: () => invoke<void>("saves_manifest_refresh"),
  searchManifest: (query: string) => invoke<string[]>("saves_manifest_search", { query }),
  addBackend: (backend: NewBackend) => invoke<BackendView>("saves_backend_add", { backend }),
  removeBackend: (id: number) => invoke<void>("saves_backend_remove", { id }),
  setBackendEnabled: (id: number, enabled: boolean) => invoke<void>("saves_backend_set_enabled", { id, enabled }),
  testBackend: (id: number) => invoke<void>("saves_backend_test", { id }),
  gameSaves: (gameId: number) => invoke<GameSaves>("game_saves", { gameId }),
  setSavePrefs: (gameId: number, prefs: SavePrefs) => invoke<void>("game_saves_set_prefs", { gameId, prefs }),
  backupSaves: (gameId: number) => invoke<BackupReport>("game_saves_backup", { gameId }),
  snapshots: (gameId: number) => invoke<SnapshotList>("game_saves_snapshots", { gameId }),
  restoreSnapshot: (gameId: number, backendId: number, snapshotId: string) =>
    invoke<RestoreReport>("game_saves_restore", { gameId, backendId, snapshotId }),
  deleteSnapshot: (gameId: number, backendId: number, snapshotId: string) =>
    invoke<void>("game_saves_delete_snapshot", { gameId, backendId, snapshotId }),
  pendingConflict: () => invoke<SaveConflict | null>("saves_pending_conflict"),
  openSaveHistory: () => invoke<void>("saves_open_history"),
};

export const events = {
  quick: (h: () => void) => listen("launcher://quick", h),
  storeUpdated: (h: () => void) => listen("store://updated", () => h()),
  scanFinished: (h: (r: PlatformScan[]) => void) => listen<PlatformScan[]>("library://scan-finished", (e) => h(e.payload)),
  accountsSynced: (h: (r: AccountSyncReport[]) => void) =>
    listen<AccountSyncReport[]>("accounts://synced", (e) => h(e.payload)),
  artworkUpdated: (h: () => void) => listen<number>("artwork://updated", () => h()),
  updatesChecked: (h: () => void) => listen("library://updates-checked", () => h()),
  updateJobs: (h: (jobs: UpdateJob[]) => void) => listen<UpdateJob[]>("updates://jobs", (e) => h(e.payload)),
  themeChanged: (h: (t: Theme) => void) => listen<Theme>("theme://changed", (e) => h(e.payload)),
  themesListed: (h: () => void) => listen("theme://list-changed", () => h()),
  live: (h: (l: LiveSession[]) => void) => listen<LiveSession[]>("tracker://live", (e) => h(e.payload)),
  settingsChanged: (h: () => void) => listen("settings://changed", () => h()),
  savesChanged: (h: (gameId: number) => void) => listen<number>("saves://changed", (e) => h(e.payload)),
  savesConflict: (h: (c: SaveConflict) => void) => listen<SaveConflict>("saves://conflict", (e) => h(e.payload)),
  manifest: (h: () => void) => listen("saves://manifest", () => h()),
};

export type { UnlistenFn };

/** URL for a cached artwork file, cache-busted by version. */
export function artUrl(img: ArtImage | null | undefined): string | undefined {
  return img ? `${convertFileSrc(img.path)}?v=${img.version}` : undefined;
}

/** Small rendition of a hero for tiles (written next to it by the artwork service). */
export function thumbUrl(img: ArtImage | null | undefined): string | undefined {
  return img ? `${convertFileSrc(img.path.replace(/\.webp$/, ".thumb.webp"))}?v=${img.version}` : undefined;
}

/** Split a command line into arguments, honoring double quotes. */
export function splitArgs(line: string): string[] {
  const out: string[] = [];
  const re = /"([^"]*)"|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(line))) out.push(m[1] ?? m[2]);
  return out;
}

export function joinArgs(args: string[]): string {
  return args.map((a) => (/\s/.test(a) ? `"${a}"` : a)).join(" ");
}
