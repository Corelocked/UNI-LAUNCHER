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
import { UpdateDialog } from "./components/UpdateDialog";
import { updates } from "./updates";
import { TopBar } from "./components/TopBar";
import { PLATFORMS } from "./platforms";
import { store } from "./store";
import { applyTheme } from "./theme";
import type { GameView } from "./types";

export function App() {
  const [adding, setAdding] = createSignal(false);
  const [loaded, setLoaded] = createSignal(false);

  onMount(() => {
    updates.start();
    // Cleanups must be registered synchronously, before any await.
    const onKey = (e: KeyboardEvent) => {
      const modal = adding() || store.settingsOpen() !== null || store.conflict() !== null;
      if (e.key === "Escape" && !modal && store.page() === "library" && !(e.target instanceof HTMLInputElement)) {
        store.setSelectedId(null);
      }
    };
    window.addEventListener("keydown", onKey);

    const unlisteners: Promise<UnlistenFn>[] = [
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
      events.themeChanged((theme) => applyTheme(theme)),
      events.live((live) => {
        store.setLive(live);
        // A session just started or ended: playtime and "last played" changed.
        store.refreshSoon(300);
      }),
      events.settingsChanged(async () => store.setSettings(await api.settings())),
      events.savesChanged(() => store.bumpSaves()),
      // A background refresh finished: pick up the fresh cache (no refetch).
      events.storeUpdated(() => void store.loadStore()),
      events.savesConflict((c) => store.setConflict(c)),
    ];
    onCleanup(() => {
      window.removeEventListener("keydown", onKey);
      for (const u of unlisteners) void u.then((fn) => fn());
    });

    // Render the cached library right away; the startup scan event refreshes it.
    void (async () => {
      try {
        const [theme, platforms, settings, live, pending] = await Promise.all([
          api.activeTheme(),
          api.platforms(),
          api.settings(),
          api.live(),
          api.pendingConflict(),
        ]);
        if (pending) store.setConflict(pending);
        applyTheme(theme);
        store.setLive(live);
        store.setPlatforms(platforms);
        store.setSettings(settings);
        await Promise.all([store.refresh(), store.refreshAccounts()]);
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

  // Home and Library share one scroller: the hero fills the view, the library sits below.
  let scroller!: HTMLDivElement;
  let appEl!: HTMLDivElement;
  const maxScroll = () => scroller.scrollHeight - scroller.clientHeight;
  function onScroll() {
    const p = Math.min(1, scroller.scrollTop / Math.max(1, maxScroll()));
    appEl.style.setProperty("--scroll", p.toFixed(3));
    const next = p > 0.5 ? "library" : "home";
    if (store.page() === "home" || store.page() === "library") {
      if (store.page() !== next) store.setPage(next);
    }
  }
  store.onNavigate((p) => {
    if (p !== "home" && p !== "library") return;
    // The scroller may have just been unhidden; wait for layout.
    requestAnimationFrame(() => scroller.scrollTo({ top: p === "home" ? 0 : maxScroll(), behavior: "smooth" }));
  });

  const backdrop = () => {
    const g = store.featured();
    return artUrl(g?.hero ?? g?.cover);
  };

  return (
    <div class="app" ref={appEl} classList={{ [`page-${store.page()}`]: true }}>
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
          style={{ display: store.page() === "activity" || store.page() === "store" ? "none" : undefined }}
        >
          <HomeView onPlay={play} />
          <LibraryPage loaded={loaded()} onPlay={play} onAddGame={() => setAdding(true)} />
        </div>
        <Show when={store.page() === "activity"}>
          <StatsView />
        </Show>
        <Show when={store.page() === "store"}>
          <StoreView />
        </Show>
      </main>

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
