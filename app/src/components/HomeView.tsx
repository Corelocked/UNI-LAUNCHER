import { For, Show, createEffect, createSignal, on, onCleanup, onMount } from "solid-js";
import { artUrl } from "../api";
import { useClock } from "../clock";
import { duration, elapsed, relativeTime } from "../format";
import { store } from "../store";
import type { GameView } from "../types";
import { launchLabel } from "./DetailPanel";
import { Art, Tile, gameLine, primarySource } from "./GameCard";
import { Icon } from "./Icon";

/** Home: the featured game big, with recently played games underneath. */
export function HomeView(props: { onPlay: (g: GameView) => void }) {
  const now = useClock();

  const details = (g: GameView) => {
    store.setSelectedId(g.id);
    store.navigate("library");
  };

  // The row shows as many tiles as fit, then the "all games" tile (no sideways scrolling).
  const TILE_MIN = 230;
  const GAP = 20;
  const MORE_W = 96;
  const [fit, setFit] = createSignal(5);
  let row: HTMLDivElement | undefined;
  onMount(() => {
    const ro = new ResizeObserver(() => {
      if (!row) return;
      setFit(Math.max(1, Math.floor((row.clientWidth - MORE_W) / (TILE_MIN + GAP))));
      // Tell the scroller how tall the strip is that stays visible above the library.
      row.closest<HTMLElement>(".scroller")?.style.setProperty("--peek", `${row.offsetHeight + 76}px`);
    });
    const watch = () => row && ro.observe(row);
    queueMicrotask(watch);
    createEffect(on(() => store.recent().length > 0, () => queueMicrotask(watch)));
    onCleanup(() => ro.disconnect());
  });
  const shown = () => store.recent().slice(0, fit());

  return (
    <section class="home">
      <Show
        when={store.featured()}
        fallback={
          <div class="home-info">
            <h1 class="home-title">Welcome</h1>
            <p class="home-sub">
              {store.scanning()
                ? "Scanning your launchers…"
                : "Install a launcher, link an account, or add a game to get started."}
            </p>
            <div class="home-actions">
              <button class="btn btn-primary btn-lg" onClick={() => store.setSettingsOpen("accounts")}>
                Link accounts
              </button>
            </div>
          </div>
        }
      >
        {(g) => {
          const source = () => primarySource(g());
          const live = () => store.playing().get(g().id);
          return (
            <div class="home-info">
              <Show when={g().logo} fallback={<h1 class="home-title">{g().title}</h1>}>
                <div class="home-logo">
                  <Art src={artUrl(g().logo)} title={g().title} fit="contain" />
                </div>
                <h1 class="sr-only">{g().title}</h1>
              </Show>
              <p class="home-sub">{gameLine(g())}</p>
              <p class="home-meta">
                <Show
                  when={live()}
                  fallback={
                    <>
                      {g().last_played ? `Played ${relativeTime(g().last_played)}` : "Not played yet"}
                      <Show when={g().playtime_secs}> · {duration(g().playtime_secs)} total</Show>
                    </>
                  }
                >
                  {(l) => (
                    <>
                      <span class="live-dot" /> Playing now · {elapsed(l().started_at, now())}
                    </>
                  )}
                </Show>
              </p>
              <div class="home-actions">
                <Show when={source()}>
                  {(s) => (
                    <button
                      class="btn btn-primary btn-lg"
                      disabled={!s().installed && !s().exe_override && !s().can_install}
                      onClick={() => props.onPlay(g())}
                    >
                      {launchLabel(s()) === "Play" ? "Launch" : launchLabel(s())}
                    </button>
                  )}
                </Show>
                <button class="bar-btn home-more" title="Details and options" onClick={() => details(g())}>
                  <Icon name="sliders" size={20} />
                </button>
              </div>
            </div>
          );
        }}
      </Show>

      <Show when={store.recent().length > 0}>
        <div class="home-row" ref={row} style={{ "--fit": String(shown().length) }}>
          <For each={shown()}>
            {(g) => (
              <Tile
                home
                game={g}
                selected={store.featured()?.id === g.id}
                onSelect={() => store.setSelectedId(g.id)}
                onPlay={() => props.onPlay(g)}
              />
            )}
          </For>
          <button class="home-all" title="All games" onClick={() => store.navigate("library")}>
            <span class="dots" aria-hidden="true">
              <For each={[0, 1, 2, 3, 4, 5, 6, 7, 8]}>{() => <i />}</For>
            </span>
          </button>
        </div>
      </Show>
    </section>
  );
}
