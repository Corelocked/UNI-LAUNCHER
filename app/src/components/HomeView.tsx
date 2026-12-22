import { For, Show, createEffect, createSignal, on, onCleanup, onMount } from "solid-js";
import { api, artUrl } from "../api";
import { useClock } from "../clock";
import { duration, elapsed, relativeTime } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { GameView } from "../types";
import { launchLabel } from "./DetailPanel";
import { Art, Tile, primarySource } from "./GameCard";
import { Icon } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";

/** Home: calm, cinematic showcase for the featured game + recent shelf. */
export function HomeView(props: { onPlay: (g: GameView) => void }) {
  const now = useClock();
  const [logoFailed, setLogoFailed] = createSignal(false);

  createEffect(
    on(
      () => [store.featured()?.id, store.featured()?.logo?.path, store.featured()?.logo?.version] as const,
      () => setLogoFailed(false),
    ),
  );

  const details = (g: GameView) => {
    store.setSelectedId(g.id);
    store.navigate("library");
  };

  // Fit as many crisp 16:9 tiles across the shelf as comfortably fit.
  const TILE_MIN = 228;
  const GAP = 16;
  const [fit, setFit] = createSignal(5);
  let row: HTMLDivElement | undefined;
  onMount(() => {
    const ro = new ResizeObserver(() => {
      if (!row) return;
      setFit(Math.max(1, Math.min(6, Math.floor((row.clientWidth + GAP) / (TILE_MIN + GAP)))));
    });
    const watch = () => row && ro.observe(row);
    queueMicrotask(watch);
    createEffect(on(() => store.recent().length > 0, () => queueMicrotask(watch)));
    onCleanup(() => ro.disconnect());
  });
  const [next, setNext] = createSignal(false);
  createEffect(on(() => store.settings()["ui:shelf"], (shelf) => setNext(shelf === "queue")));
  const showQueue = () => next() && store.queue().length > 0;
  const shown = () => (showQueue() ? store.queue() : store.recent()).slice(0, fit());

  return (
    <section class="home" data-sn-skip={store.tv() ? "" : undefined}>
      <Show
        when={store.featured()}
        fallback={
          <div class="home-info">
            <h1 class="home-title">Welcome to Uni Launcher</h1>
            <p class="home-meta-row">
              {store.scanning()
                ? "Scanning your launchers…"
                : "Link an account or add a game to build your unified library."}
            </p>
            <div class="home-actions">
              <button class="btn btn-primary btn-lg" onClick={() => store.setSettingsOpen("accounts")}>
                Link accounts
              </button>
              <button class="btn-glass" onClick={() => store.navigate("library")}>
                Open Library
              </button>
            </div>
          </div>
        }
      >
        {(g) => {
          const source = () => primarySource(g());
          const live = () => store.playing().get(g().id);
          const showLogo = () => !!g().logo && !logoFailed();
          return (
            <div class="home-info">
              <Show when={showLogo()} fallback={<h1 class="home-title">{g().title}</h1>}>
                <div class="home-logo">
                  <Art src={artUrl(g().logo)} title={g().title} fit="contain" onError={() => setLogoFailed(true)} />
                </div>
                <h1 class="sr-only">{g().title}</h1>
              </Show>

              <div class="home-meta-row">
                <Show when={live()}>
                  {(l) => (
                    <span class="home-live-pill">
                      <span class="live-dot" /> Playing · {elapsed(l().started_at, now())}
                    </span>
                  )}
                </Show>
                <Show when={source()}>
                  {(s) => (
                    <>
                      <PlatformBadge platform={s().platform} size="sm" />
                      <span>{PLATFORMS[s().platform].name}</span>
                    </>
                  )}
                </Show>
                <Show when={g().playtime_secs}>
                  <span class="home-meta-dot" aria-hidden="true" />
                  <span>{duration(g().playtime_secs)}</span>
                </Show>
                <Show when={!live() && g().last_played}>
                  <span class="home-meta-dot" aria-hidden="true" />
                  <span>Played {relativeTime(g().last_played)}</span>
                </Show>
              </div>

              <div class="home-actions">
                <Show when={source()}>
                  {(s) => {
                    const label = () => (launchLabel(s()) === "Play" ? "Launch" : launchLabel(s()));
                    return (
                      <button
                        class="btn btn-primary btn-lg"
                        disabled={!s().installed && !s().exe_override && !s().can_install}
                        onClick={() => props.onPlay(g())}
                      >
                        <Icon name="play" size={15} solid />
                        {label()}
                      </button>
                    );
                  }}
                </Show>
                <button class="btn-glass" onClick={() => details(g())}>
                  Details
                </button>
                <button
                  class="btn-glass btn-glass-icon"
                  classList={{ fav: g().favorite }}
                  title={g().favorite ? "Remove from favorites" : "Add to favorites"}
                  onClick={() => void store.act(() => api.setFavorite(g().id, !g().favorite))}
                >
                  <Icon name="star" size={17} solid={g().favorite} />
                </button>
              </div>
            </div>
          );
        }}
      </Show>

      <Show when={store.recent().length > 0}>
        <div class="home-shelf">
          <div class="home-shelf-head">
            <div class="shelf-switch">
              <button class="home-shelf-label" aria-pressed={!showQueue()} onClick={() => setNext(false)}>Recently played</button>
              <Show when={store.queue().length}>
                <button class="home-shelf-label" aria-pressed={showQueue()} onClick={() => setNext(true)}>Play Next · {store.queue().length}</button>
              </Show>
            </div>
            <button class="home-view-all" onClick={() => store.navigate("library")}>
              All {store.games().filter((g) => !g.hidden).length} games
              <Icon name="arrowRight" size={14} />
            </button>
          </div>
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
          </div>
        </div>
      </Show>
    </section>
  );
}
