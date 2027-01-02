import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { api, artUrl, events, type UnlistenFn } from "./api";
import { AddGameDialog } from "./components/AddGameDialog";
import { ConflictDialog } from "./components/ConflictDialog";
import { Art, primarySource } from "./components/GameCard";
import { HomeView } from "./components/HomeView";
import { LibraryPage } from "./components/LibraryPage";
import { SettingsDialog } from "./components/Settings";
import { StatsView } from "./components/StatsView";
import { StoreView } from "./components/StoreView";
import { QuickLaunch } from "./components/QuickLaunch";
import { StorageView } from "./components/StorageView";
import { ControllerView } from "./components/ControllerView";
import { TopBar } from "./components/TopBar";
import { UpdateDialog } from "./components/UpdateDialog";
import { PLATFORMS } from "./platforms";
import { store } from "./store";
import { applyTheme } from "./theme";
import type { GameView } from "./types";
import { offerTaskbar } from "./components/TaskbarSettings";
import { updates } from "./updates";

export function App() {
  const [adding, setAdding] = createSignal(false);
  const [loaded, setLoaded] = createSignal(false);
  const [storeBackdrop, setStoreBackdrop] = createSignal<string | undefined>(undefined);
  const [storeHeroTop, setStoreHeroTop] = createSignal(true);
  const [actBackdrop, setActBackdrop] = createSignal<string | undefined>(undefined);
  const [actHeroTop, setActHeroTop] = createSignal(true);

  onMount(() => {
    const report = (e: unknown) => store.toast(String(e), "error");
    // Cleanups must be registered synchronously, before any await.
    const onKey = (e: KeyboardEvent) => {
      const modal = store.quick() || store.tv() || adding() || store.settingsOpen() !== null || store.conflict() !== null;
      if (e.key === "Escape" && !modal && store.page() === "library" && !(e.target instanceof HTMLInputElement)) {
        store.setSelectedId(null);
      }
    };
    window.addEventListener("keydown", onKey);

    async function quickRequest() {
      if (await api.takeQuick() && !document.querySelector(".modal-backdrop") && !store.tv()) store.setQuick(true);
    }
    const quickListener = events.quick(() => void quickRequest().catch(report));
    const unlisteners: Promise<UnlistenFn>[] = [
      quickListener,
      events.scanFinished(async (report) => {
        store.setScanReport(report);
        await store.refresh();
      }),
      events.accountsSynced(async (reports) => {
        for (const r of reports) {
          if (r.error) store.toast(`${PLATFORMS[r.platform].name} sync failed: ${r.error}`, "error");
        }
        await Promise.all([store.refresh(), store.refreshAccounts()]);
      }),
      events.artworkUpdated(() => store.refreshSoon()),
      events.updatesChecked(() => store.refreshSoon()),
      events.updateJobs((jobs) => store.setUpdateJobs(jobs)),
      events.themeChanged((theme) => applyTheme(theme)),
      events.live((live) => {
        store.setLive(live);
        // A session just started or ended: playtime and "last played" changed.
        store.refreshSoon(300);
      }),
      events.settingsChanged(() => void store.reloadSettings().catch(report)),
      events.savesChanged(() => store.bumpSaves()),
      // A background refresh finished: pick up the fresh cache (no refetch).
      events.storeUpdated(() => void store.loadStore()),
      events.savesConflict(() => {
        void api.pendingConflict().then((c) => { if (c) store.setConflict(c); }).catch(report);
      }),
    ];
    onCleanup(() => {
      window.removeEventListener("keydown", onKey);
      for (const u of unlisteners) void u.then((fn) => fn());
    });

    // Render the cached library right away; the startup scan event refreshes it.
    void (async () => {
      try {
        const [theme, platforms, , live, pending, jobs] = await Promise.all([
          api.activeTheme(),
          api.platforms(),
          store.reloadSettings(),
          api.live(),
          api.pendingConflict(),
          api.updateJobs(),
        ]);
        store.setUpdateJobs(jobs);
        if (pending) store.setConflict(pending);
        applyTheme(theme);
        store.setLive(live);
        store.setPlatforms(platforms);
        store.applyDefaults();
        updates.start();
        await Promise.all([store.refresh(), store.refreshAccounts(), quickListener]);
        await quickRequest();
        if (!store.quick() && !store.conflict() && !store.settingsOpen() && store.page() === "home") {
          store.openStartPage();
        }
        if (!store.quick() && !store.conflict() && !store.tv()) void offerTaskbar().catch(report);
      } catch (e) {
        store.toast(String(e), "error");
      } finally {
        setLoaded(true);
      }
    })();
  });

  function play(game: GameView) {
    const source = primarySource(game);
    if (!source) return;
    store.setSelectedId(game.id);
    if (!source.installed && !source.exe_override && !source.can_install) return;
    void store.launch(source.id);
  }

  // Home and Library share one vertical scroller: Home fills the first screen, Library sits directly below.
  let scroller!: HTMLDivElement;
  let appEl!: HTMLDivElement;
  let lastPage = store.page();
  const maxScroll = () => scroller.scrollHeight - scroller.clientHeight;
  function onScroll() {
    // Big Picture shows Library alone (no Home above it), so scroll position says nothing about the page.
    if (store.tv()) return;
    const p = Math.min(1, scroller.scrollTop / Math.max(1, maxScroll()));
    appEl.style.setProperty("--scroll", p.toFixed(3));
    const next = p > 0.5 ? "library" : "home";
    if (store.page() === "home" || store.page() === "library") {
      if (store.page() !== next) store.setPage(next);
      lastPage = next;
    }
  }
  store.onNavigate((p) => {
    const fromOther = lastPage !== "home" && lastPage !== "library";
    lastPage = p;
    if (p === "store") {
      appEl.style.setProperty("--store-scroll", "0");
      setStoreHeroTop(true);
      return;
    }
    if (p === "activity") {
      appEl.style.setProperty("--act-scroll", "0");
      setActHeroTop(true);
      return;
    }
    if (p !== "home" && p !== "library") return;
    const instant = fromOther || !loaded();
    if (instant) appEl.style.setProperty("--scroll", p === "home" ? "0" : "1");
    requestAnimationFrame(() =>
      scroller.scrollTo({
        top: p === "home" ? 0 : maxScroll(),
        behavior: instant ? "instant" : "smooth",
      }),
    );
  });

  const backdrop = () => {
    if (store.page() === "store") return storeBackdrop();
    if (store.page() === "activity") return actBackdrop() ?? artUrl(store.featured()?.hero ?? store.featured()?.cover);
    const g = store.featured();
    return artUrl(g?.hero ?? g?.cover);
  };

  const heroTop = () =>
    (store.page() === "store" && storeHeroTop()) || (store.page() === "activity" && actHeroTop());

  return (
    <div
      class="app"
      ref={appEl}
      classList={{
        [`page-${store.page()}`]: true,
        "hero-at-top": heroTop(),
      }}
    >
      <div class="app-bg" aria-hidden="true" />
      <Show when={backdrop()} keyed>
        {(src) => (
          <div class="backdrop" aria-hidden="true">
            <Art src={src} title="" />
          </div>
        )}
      </Show>
      <div class="backdrop-shade" aria-hidden="true" />

      <TopBar />
      <main class="page">
        <div
          class="scroller"
          ref={scroller}
          onScroll={onScroll}
          style={{ display: store.page() === "home" || store.page() === "library" ? undefined : "none" }}
        >
          <HomeView onPlay={play} />
          <LibraryPage loaded={loaded()} onPlay={play} onAddGame={() => setAdding(true)} />
        </div>
        <Show when={store.page() === "storage"}><StorageView /></Show>
        <Show when={store.page() === "activity"}>
          <StatsView
            onBackdrop={setActBackdrop}
            onScrollProgress={(p) => {
              appEl.style.setProperty("--act-scroll", p.toFixed(3));
              setActHeroTop(p < 0.5);
            }}
          />
        </Show>
        <Show when={store.page() === "store"}>
          <StoreView
            onBackdrop={setStoreBackdrop}
            onScrollProgress={(p) => {
              appEl.style.setProperty("--store-scroll", p.toFixed(3));
              setStoreHeroTop(p < 0.5);
            }}
          />
        </Show>
      </main>

      <Show when={store.quick()}><QuickLaunch play={play} /></Show>
      <Show when={store.tv()}><ControllerView /></Show>
      <Show when={adding()}>
        <AddGameDialog onClose={() => setAdding(false)} />
      </Show>
      <Show when={store.settingsOpen()}>{(tab) => <SettingsDialog initialTab={tab()} />}</Show>
      <Show when={store.conflict()}>{(c) => <ConflictDialog conflict={c()} />}</Show>
      <UpdateDialog />

      <div class="toasts" aria-live="polite">
        <For each={store.toasts()}>{(t) => <div class={`toast toast-${t.kind}`}>{t.text}</div>}</For>
      </div>
    </div>
  );
}
