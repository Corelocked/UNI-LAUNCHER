import { createMemo, createRoot, createSignal } from "solid-js";
import { api, artUrl } from "./api";
import type { ActiveController, ControllerFamily } from "./gamepad";
import type {
  AccountView,
  CollectionView,
  GameView,
  GameEdit,
  Layout,
  LiveSession,
  Page,
  PlatformId,
  PlatformInfo,
  PlatformScan,
  SaveChoice,
  SaveConflict,
  SettingsTab,
  SortKey,
  SourceView,
  StoreFeed,
  UpdateJob,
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
  const [quick, setQuick] = createSignal(false);
  const [tv, setTvSignal] = createSignal(false);
  /** In Big Picture: true while its spotlight home is shown, false while a full page (Library, Store…) is. */
  const [tvHome, setTvHome] = createSignal(true);
  /** Shared live controller state so Big Picture Spotlight & TopBar render identical adaptive prompts. */
  const [bpDevice, setBpDevice] = createSignal<ActiveController>({
    family: "keyboard",
    name: "Keyboard",
    connected: false,
  });
  const [settings, setSettings] = createSignal<Record<string, unknown>>({});
  const BP_OVERRIDE_CYCLE: (ControllerFamily | null)[] = [null, "xbox", "playstation", "nintendo", "steam"];
  const bpOverride = createMemo(() => BP_OVERRIDE_CYCLE.find(f => f === settings()["ui:prompts"]) ?? null);
  const bpFamily = createMemo<ControllerFamily>(() => bpOverride() ?? bpDevice().family);
  const BP_FAMILY_LABEL: Record<ControllerFamily, string> = {
    xbox: "Xbox",
    playstation: "PlayStation",
    nintendo: "Nintendo",
    steam: "Steam Deck",
    generic: "Controller",
    keyboard: "Keyboard",
  };
  const bpDeviceLabel = () => {
    const ov = bpOverride();
    if (ov) return `${BP_FAMILY_LABEL[ov]} prompts`;
    return bpDevice().name;
  };
  function cycleBpOverride() {
    const idx = BP_OVERRIDE_CYCLE.indexOf(bpOverride());
    const next = BP_OVERRIDE_CYCLE[(idx + 1) % BP_OVERRIDE_CYCLE.length];
    void setSetting("ui:prompts", next).then(() => {
      toast(next ? `Controller prompts: ${BP_FAMILY_LABEL[next]}` : "Controller prompts: Auto-detect");
    }).catch((e) => toast(String(e), "error"));
  }
  function setTv(on: boolean) {
    setTvHome(true);
    setTvSignal(on);
  }
  const [games, setGames] = createSignal<GameView[]>([]);
  const [platforms, setPlatforms] = createSignal<PlatformInfo[]>([]);
  const [collections, setCollections] = createSignal<CollectionView[]>([]);
  const [accounts, setAccounts] = createSignal<AccountView[]>([]);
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
  const [selectedId, setSelection] = createSignal<number | null>(null);
  const [sourceId, setSourceId] = createSignal<number | null>(null);
  function setSelectedId(id: number | null, copy: number | null = null) {
    setSourceId(copy);
    setSelection(id);
  }
  const [toasts, setToasts] = createSignal<Toast[]>([]);
  const [settingsOpen, setSettingsOpen] = createSignal<SettingsTab | null>(null);
  /** source id -> the update this app is installing for it. */
  const [updateJobs, setJobs] = createSignal<Map<number, UpdateJob>>(new Map());
  function setUpdateJobs(jobs: UpdateJob[]) {
    setJobs(new Map(jobs.map((j) => [j.source_id, j])));
  }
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
  let refetchStore = false;
  async function loadStore(force = false) {
    if (storeLoading()) {
      refetchStore ||= force;
      return;
    }
    setStoreLoading(true);
    try {
      do {
        refetchStore = false;
        const feed = await api.storeFeed(force);
        if (!refetchStore) {
          setStoreTime(Date.now() / 1000);
          setStoreFeed(feed);
        }
        force = true;
      } while (refetchStore);
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setStoreLoading(false);
      if (refetchStore) void loadStore(true);
    }
  }
  const [storeTime, setStoreTime] = createSignal(Date.now() / 1000);
  window.setInterval(() => {
    if (storeFeed()?.free.length) setStoreTime(Date.now() / 1000);
  }, 30000);
  /** Games free to keep right now (for the nav badge). */
  const freeNow = createMemo(() => {
    const now = storeTime();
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
  const featured = createMemo(() => {
    const game = selected();
    return game && !game.hidden ? game : recent()[0] ?? null;
  });

  /** Layout is remembered per view (all / favorites / hidden / each collection). */
  function layoutFor(target: View): Layout {
    const saved = settings()[`layout:${target}`] as Partial<Layout> | undefined;
    return { ...DEFAULT_LAYOUT, ...saved };
  }
  const layout = createMemo(() => layoutFor(view()));

  async function setLayout(patch: Partial<Layout>, target = view()) {
    const key = `layout:${target}`;
    const next = { ...layoutFor(target), ...patch };
    await setSetting(key, next).catch((e) => toast(String(e), "error"));
  }

  // Serialize IPC with external reloads. Keep the latest pending edit visible
  // until it succeeds or rolls back to the last confirmed value.
  let confirmed: Record<string, unknown> = {};
  const pending = new Map<string, { value: unknown }>();
  let writes = Promise.resolve();
  const [region, setRegion] = createSignal("");
  function publishSettings() {
    const next = { ...confirmed };
    for (const [key, edit] of pending) next[key] = edit.value;
    setSettings(next);
    setRegion(String(confirmed["store:country"] ?? ""));
  }
  function enqueue(task: () => Promise<void>) {
    const result = writes.then(task);
    writes = result.catch(() => {});
    return result;
  }
  function reloadSettings() {
    return enqueue(async () => {
      confirmed = await api.settings();
      publishSettings();
    });
  }
  function setSetting(key: string, value: unknown) {
    const edit = { value };
    pending.set(key, edit);
    publishSettings();
    return enqueue(async () => {
      try {
        await api.setSetting(key, value);
        confirmed[key] = value;
      } finally {
        if (pending.get(key) === edit) pending.delete(key);
        publishSettings();
      }
    });
  }

  function applyDefaults() {
    const sort = settings()["ui:sort"];
    setSort(sort === "az" || sort === "playtime" ? sort : "recent");
    setInstalledOnly(settings()["ui:installed"] !== false);
  }
  function openStartPage() {
    const page = settings()["ui:start"];
    if (page === "tv") setTv(true);
    else if (page === "library" || page === "store" || page === "activity" || page === "storage") navigate(page);
  }

  const queue = createMemo(() => games().filter(g => !g.hidden && g.queue_position != null)
    .sort((a, b) => a.queue_position! - b.queue_position!));
  function edit(id: number, change: GameEdit) {
    return act(() => api.editGame(id, change));
  }
  const [rule, setRule] = createSignal("any");
  type Preset = { name: string; rule: string; installed: boolean; platform: PlatformId | null; sort: SortKey };
  const presets = () => (settings()["ui:presets"] as Preset[] | undefined) ?? [];
  function applyPreset(name: string) {
    const preset = presets().find(p => p.name === name);
    if (!preset) return;
    setRule(preset.rule);
    setInstalledOnly(preset.installed);
    setPlatformFilter(preset.platform);
    setSort(preset.sort);
    setView("all");
    search("");
  }
  function savePreset(name: string, remove = false) {
    const next = presets().filter(p => p.name !== name);
    if (!remove) next.push({ name, rule: rule(), installed: installedOnly(), platform: platformFilter(), sort: sort() });
    return act(() => setSetting("ui:presets", next));
  }

  function inView(g: GameView, v: View): boolean {
    if (v === "hidden") return g.hidden;
    if (g.hidden) return false;
    if (v === "queue") return g.queue_position != null;
    switch (rule()) {
      case "any": break;
      case "unplayed": if (g.progress || g.last_played || g.playtime_secs) return false; break;
      case "coop": if (!g.local_coop) return false; break;
      case "duplicates": if (g.sources.length < 2) return false; break;
      case "owned":
      case "subscription": break; // Checked per copy below.
      default: if (g.progress !== rule()) return false;
    }
    if (v === "favorites") return g.favorite;
    if (v.startsWith("collection:")) return g.collections.includes(Number(v.slice(11)));
    return true;
  }

  function matchesCopy(s: SourceView) {
    if (installedOnly() && !s.installed) return false;
    if (view() === "queue" || view() === "hidden") return true;
    if (rule() === "subscription") return s.access === "subscription";
    if (rule() === "owned") return s.owned || s.access === "owned";
    return true;
  }

  /** Games after view/platform/installed filters, before search and sorting. */
  const filtered = createMemo(() => {
    const v = view();
    const p = platformFilter();
    return games().filter((g) => inView(g, v) && g.sources.some((s) => (!p || s.platform === p) && matchesCopy(s)));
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
    if (view() === "queue") out.sort((a, b) => a.queue_position! - b.queue_position!);
    else if (s === "az") out.sort(az);
    else if (s === "recent") out.sort((a, b) => (b.last_played ?? 0) - (a.last_played ?? 0) || az(a, b));
    else out.sort((a, b) => (b.playtime_secs ?? 0) - (a.playtime_secs ?? 0) || az(a, b));
    return out;
  });

  /** Per-platform counts for the sidebar, respecting the installed/view filters. */
  const platformCounts = createMemo(() => {
    const counts = new Map<PlatformId, number>();
    const v = view();
    for (const g of games()) {
      if (!inView(g, v)) continue;
      for (const p of new Set(g.sources.filter(matchesCopy).map((s) => s.platform))) {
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

  let refreshVersion = 0;
  async function refresh() {
    const version = ++refreshVersion;
    const [list, cols] = await Promise.all([api.list(), api.collections()]);
    if (version !== refreshVersion) return;
    setGames(list);
    setCollections(cols);
    const q = query();
    if (q.trim()) await rank(q, ++searchVersion);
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

  let launching = false;
  /** Launch through the save-sync check; a conflict opens the dialog instead. */
  async function launch(sourceId: number, choice: SaveChoice | null = null) {
    if (launching) return;
    launching = true;
    try {
      setConflict(await api.launch(sourceId, choice, tv() && settings()["ui:keep_tv"] !== false));
    } catch (e) {
      toast(String(e), "error");
    } finally {
      launching = false;
    }
    await refresh().catch((e) => toast(String(e), "error"));
  }

  let searchVersion = 0;
  async function rank(q: string, version: number) {
    try {
      const ids = await api.search(q);
      if (version === searchVersion) setSearchIds(ids);
    } catch (e) {
      if (version !== searchVersion) return;
      setSearchIds(null);
      toast(String(e), "error");
    }
  }
  let searchTimer: number | undefined;
  function search(q: string) {
    const version = ++searchVersion;
    setQuery(q);
    clearTimeout(searchTimer);
    if (!q.trim()) {
      setSearchIds(null);
      return;
    }
    // Light debounce: ranking is sub-millisecond, this only batches IPC while typing fast.
    searchTimer = window.setTimeout(() => {
      if (version === searchVersion) void rank(q, version);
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
    updateJobs, setUpdateJobs,
    quick, setQuick, tv, setTv, tvHome, setTvHome,
    bpDevice, setBpDevice, bpOverride, bpFamily, bpDeviceLabel, cycleBpOverride,
    queue, edit, rule, setRule, presets, savePreset, applyPreset,
    games,
    platforms,
    setPlatforms,
    platformIcons,
    collections,
    accounts,
    refreshAccounts,
    settings,
    reloadSettings,
    setSetting,
    applyDefaults,
    openStartPage,
    region,
    storeTime,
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
    layoutFor,
    setLayout,
    selectedId,
    setSelectedId,
    sourceId,
    setSourceId,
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
