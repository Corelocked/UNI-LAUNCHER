import { createMemo, createRoot, createSignal } from "solid-js";
import { api, artUrl } from "./api";
import type {
  AccountView,
  CollectionView,
  GameView,
  Layout,
  LiveSession,
  Page,
  PlatformId,
  PlatformInfo,
  PlatformScan,
  SaveChoice,
  SaveConflict,
  SortKey,
  StoreFeed,
  View,
} from "./types";

export interface Toast {
  id: number;
  kind: "error" | "info";
  text: string;
}

const DEFAULT_LAYOUT: Layout = { mode: "hero", density: "comfortable" };

// App-wide state. Created once in its own reactive root so modules can share it.
export const store = createRoot(() => {
  const [games, setGames] = createSignal<GameView[]>([]);
  const [platforms, setPlatforms] = createSignal<PlatformInfo[]>([]);
  const [collections, setCollections] = createSignal<CollectionView[]>([]);
  const [accounts, setAccounts] = createSignal<AccountView[]>([]);
  const [settings, setSettings] = createSignal<Record<string, unknown>>({});
  const [scanReport, setScanReport] = createSignal<PlatformScan[]>([]);
  const [scanning, setScanning] = createSignal(false);

  const [query, setQuery] = createSignal("");
  const [searchIds, setSearchIds] = createSignal<number[] | null>(null);
  const [platformFilter, setPlatformFilter] = createSignal<PlatformId | null>(null);
  const [installedOnly, setInstalledOnly] = createSignal(true);
  const [page, setPage] = createSignal<Page>("home");
  // Home and Library are one scrolling page; the shell registers how to scroll between them.
  let scrollTo: ((p: Page) => void) | null = null;
  function navigate(p: Page) {
    setPage(p);
    scrollTo?.(p);
  }
  const [view, setView] = createSignal<View>("all");
  const [sort, setSort] = createSignal<SortKey>("recent");
  const [selectedId, setSelectedId] = createSignal<number | null>(null);
  const [toasts, setToasts] = createSignal<Toast[]>([]);
  const [settingsOpen, setSettingsOpen] = createSignal<
    null | "accounts" | "appearance" | "activity" | "saves" | "library"
  >(null);
  const [live, setLive] = createSignal<LiveSession[]>([]);
  /** game id -> its running session (most recent wins). */
  const playing = createMemo(() => new Map(live().map((l) => [l.game_id, l])));
  /** A save conflict waiting for the user's choice before a launch. */
  const [conflict, setConflict] = createSignal<SaveConflict | null>(null);
  /** Bumped when a game's backups change, so open panels reload. */
  const [savesVersion, setSavesVersion] = createSignal(0);

  /** platform -> asset URL of the launcher's real icon, when it is installed. */
  const [platformIcons, setPlatformIcons] = createSignal<Partial<Record<PlatformId, string>>>({});
  async function loadPlatformIcons() {
    const list = await api.platformIcons();
    setPlatformIcons(Object.fromEntries(list.map((i) => [i.platform, artUrl(i)])));
  }
  void loadPlatformIcons().catch(() => {});

  /** Store page feed; loaded when the page opens or the backend refreshes it. */
  const [storeFeed, setStoreFeed] = createSignal<StoreFeed | null>(null);
  const [storeLoading, setStoreLoading] = createSignal(false);
  async function loadStore(force = false) {
    if (storeLoading()) return;
    setStoreLoading(true);
    try {
      setStoreFeed(await api.storeFeed(force));
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setStoreLoading(false);
    }
  }
  /** Games free to keep right now (for the nav badge). */
  const freeNow = createMemo(() => {
    const now = Date.now() / 1000;
    return (storeFeed()?.free ?? []).filter((i) => (i.free_from ?? 0) <= now && (i.free_until ?? Infinity) > now);
  });

  const byId = createMemo(() => new Map(games().map((g) => [g.id, g])));
  const selected = createMemo(() => {
    const id = selectedId();
    return id == null ? null : (byId().get(id) ?? null);
  });

  /** Home page: recently played first, then favorites, then the rest of the installed games. */
  const recent = createMemo(() => {
    const visibleGames = games().filter((g) => !g.hidden && g.sources.length > 0);
    // Prefer games that can be launched right now; fall back to everything.
    const installed = visibleGames.filter((g) => g.installed);
    const pool = installed.length > 0 ? installed : visibleGames;
    const score = (g: GameView) => (g.last_played ?? 0) * 4 + (g.favorite ? 2 : 0) + (g.installed ? 1 : 0);
    return [...pool]
      .sort((a, b) => (b.last_played ?? 0) - (a.last_played ?? 0) || score(b) - score(a) || a.sort_title.localeCompare(b.sort_title))
      .slice(0, 12);
  });
  /** The game shown big on Home: the selected one, else the most recently played. */
  const featured = createMemo(() => selected() ?? recent()[0] ?? null);

  /** Layout is remembered per view (all / favorites / hidden / each collection). */
  const layout = createMemo<Layout>(() => {
    const saved = settings()[`layout:${view()}`] as Partial<Layout> | undefined;
    return { ...DEFAULT_LAYOUT, ...saved };
  });

  async function setLayout(patch: Partial<Layout>) {
    const key = `layout:${view()}`;
    const next = { ...layout(), ...patch };
    setSettings((s) => ({ ...s, [key]: next }));
    await api.setSetting(key, next).catch((e) => toast(String(e), "error"));
  }

  async function setSetting(key: string, value: unknown) {
    setSettings((s) => ({ ...s, [key]: value }));
    await api.setSetting(key, value);
  }

  function inView(g: GameView, v: View): boolean {
    if (v === "hidden") return g.hidden;
    if (g.hidden) return false;
    if (v === "favorites") return g.favorite;
    if (v.startsWith("collection:")) return g.collections.includes(Number(v.slice(11)));
    return true;
  }

  /** Games after view/platform/installed filters, before search and sorting. */
  const filtered = createMemo(() => {
    const v = view();
    const p = platformFilter();
    const inst = installedOnly();
    return games().filter((g) => {
      if (!inView(g, v)) return false;
      if (p && !g.sources.some((s) => s.platform === p)) return false;
      if (inst && !g.installed) return false;
      return true;
    });
  });

  const visible = createMemo(() => {
    const list = filtered();
    const ids = searchIds();
    if (ids) {
      // Search results keep the fuzzy-rank order.
      const allowed = new Set(list.map((g) => g.id));
      const map = byId();
      return ids.filter((id) => allowed.has(id)).map((id) => map.get(id)!);
    }
    const out = [...list];
    const s = sort();
    const az = (a: GameView, b: GameView) => a.sort_title.localeCompare(b.sort_title);
    if (s === "az") out.sort(az);
    else if (s === "recent") out.sort((a, b) => (b.last_played ?? 0) - (a.last_played ?? 0) || az(a, b));
    else out.sort((a, b) => (b.playtime_secs ?? 0) - (a.playtime_secs ?? 0) || az(a, b));
    return out;
  });

  /** Per-platform counts for the sidebar, respecting the installed/view filters. */
  const platformCounts = createMemo(() => {
    const counts = new Map<PlatformId, number>();
    const v = view();
    const inst = installedOnly();
    for (const g of games()) {
      if (!inView(g, v)) continue;
      for (const p of new Set(g.sources.filter((s) => !inst || s.installed).map((s) => s.platform))) {
        counts.set(p, (counts.get(p) ?? 0) + 1);
      }
    }
    return counts;
  });

  let toastSeq = 0;
  function toast(text: string, kind: Toast["kind"] = "info") {
    const id = ++toastSeq;
    setToasts((t) => [...t, { id, kind, text }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), kind === "error" ? 7000 : 3500);
  }

  async function refresh() {
    const [list, cols] = await Promise.all([api.list(), api.collections()]);
    setGames(list);
    setCollections(cols);
    const q = query();
    if (q.trim()) setSearchIds(await api.search(q));
  }

  async function refreshAccounts() {
    setAccounts(await api.accounts());
  }

  // Artwork arrives in many small batches; coalesce UI refreshes.
  let refreshTimer: number | undefined;
  function refreshSoon(ms = 800) {
    if (refreshTimer !== undefined) return;
    refreshTimer = window.setTimeout(() => {
      refreshTimer = undefined;
      void refresh().catch((e) => toast(String(e), "error"));
    }, ms);
  }

  /** Run an action, surface any error as a toast, then refresh the library. */
  async function act(fn: () => Promise<unknown>, ok?: string) {
    try {
      await fn();
      if (ok) toast(ok);
    } catch (e) {
      toast(String(e), "error");
    }
    await refresh().catch((e) => toast(String(e), "error"));
  }

  /** Launch through the save-sync check; a conflict opens the dialog instead. */
  async function launch(sourceId: number, choice: SaveChoice | null = null) {
    await act(async () => {
      const c = await api.launch(sourceId, choice);
      setConflict(c);
    });
  }

  let searchTimer: number | undefined;
  function search(q: string) {
    setQuery(q);
    clearTimeout(searchTimer);
    if (!q.trim()) {
      setSearchIds(null);
      return;
    }
    // Light debounce: ranking is sub-millisecond, this only batches IPC while typing fast.
    searchTimer = window.setTimeout(async () => {
      const ids = await api.search(q);
      if (query() === q) setSearchIds(ids);
    }, 40);
  }

  async function rescan() {
    if (scanning()) return;
    setScanning(true);
    try {
      setScanReport(await api.scan());
      await Promise.all([refresh(), refreshAccounts(), loadPlatformIcons().catch(() => {})]);
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setScanning(false);
    }
  }

  return {
    games,
    platforms,
    setPlatforms,
    platformIcons,
    collections,
    accounts,
    refreshAccounts,
    settings,
    setSettings,
    setSetting,
    scanReport,
    setScanReport,
    scanning,
    query,
    search,
    platformFilter,
    setPlatformFilter,
    installedOnly,
    setInstalledOnly,
    page,
    setPage,
    navigate,
    onNavigate: (fn: (p: Page) => void) => (scrollTo = fn),
    recent,
    featured,
    view,
    setView,
    sort,
    setSort,
    layout,
    setLayout,
    selectedId,
    setSelectedId,
    selected,
    visible,
    platformCounts,
    toasts,
    toast,
    refresh,
    refreshSoon,
    act,
    rescan,
    settingsOpen,
    setSettingsOpen,
    live,
    setLive,
    playing,
    launch,
    conflict,
    setConflict,
    storeFeed,
    storeLoading,
    loadStore,
    freeNow,
    savesVersion,
    bumpSaves: () => setSavesVersion((v) => v + 1),
  };
});
