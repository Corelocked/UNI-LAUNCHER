import { createVirtualizer } from "@tanstack/solid-virtual";
import { For, Index, Show, createEffect, on } from "solid-js";
import { artUrl } from "../api";
import { duration, placeholderArt, relativeTime } from "../format";
import { store } from "../store";
import type { Density, GameView } from "../types";
import { Art, gamePlatforms, primarySource } from "./GameCard";
import { Icon } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";

const ROW_H: Record<Density, number> = { compact: 44, comfortable: 58, spacious: 78 };

/** Virtualized table-like list. Fixed row height keeps scrolling O(visible rows). */
export function GameList(props: {
  games: GameView[];
  density: Density;
  selectedId: number | null;
  resetKey: unknown;
  onSelect: (id: number) => void;
  onPlay: (game: GameView) => void;
}) {
  let scrollEl!: HTMLDivElement;
  const rowH = () => ROW_H[props.density];
  const virtualizer = createVirtualizer({
    get count() {
      return props.games.length;
    },
    getScrollElement: () => scrollEl,
    estimateSize: () => rowH(),
    overscan: 8,
    paddingStart: 6,
    paddingEnd: 20,
  });
  createEffect(on(rowH, () => virtualizer.measure(), { defer: true }));
  createEffect(on(() => props.resetKey, () => scrollEl.scrollTo({ top: 0 }), { defer: true }));

  return (
    <div class="grid-scroll list-scroll" ref={scrollEl} classList={{ [`density-${props.density}`]: true }}>
      <div class="list-head">
        <span />
        <span>Title</span>
        <span>Platforms</span>
        <span>Last played</span>
        <span>Playtime</span>
        <span />
      </div>
      <div class="grid-inner" style={{ height: `${virtualizer.getTotalSize()}px` }}>
        <Index each={virtualizer.getVirtualItems()}>
          {(row) => {
            const game = () => props.games[row().index];
            return (
              <Show when={game()}>
                {(g) => {
                  const playing = () => store.playing().has(g().id);
                  return (
                    <div
                      class="list-row"
                      classList={{ selected: props.selectedId === g().id, uninstalled: !g().installed }}
                      style={{ transform: `translateY(${row().start}px)`, height: `${rowH()}px` }}
                      tabIndex={0}
                      onClick={() => props.onSelect(g().id)}
                      onDblClick={() => props.onPlay(g())}
                      onKeyDown={(e) => e.key === "Enter" && props.onPlay(g())}
                    >
                      <div class="list-thumb" style={{ background: placeholderArt(g().title) }}>
                        <Art src={artUrl(g().cover)} title={g().title} />
                      </div>
                      <div class="list-title">
                        <span class="list-title-main">
                          <Show when={g().favorite}>
                            <span class="list-fav" title="Favorite">
                              <Icon name="star" size={12} solid />
                            </span>
                          </Show>
                          <span>{g().title}</span>
                        </span>
                        <Show when={props.density !== "compact"}>
                          <small>
                            {playing()
                              ? "Playing now"
                              : (primarySource(g())?.subtitle ?? (g().installed ? "Installed" : "Not installed"))}
                          </small>
                        </Show>
                      </div>
                      <div class="list-badges">
                        <For each={gamePlatforms(g())}>{(p) => <PlatformBadge platform={p} />}</For>
                      </div>
                      <span class="muted list-num">{relativeTime(g().last_played)}</span>
                      <span class="muted list-num">{duration(g().playtime_secs)}</span>
                      <Show
                        when={g().installed && !playing()}
                        fallback={
                          <Show when={playing()}>
                            <span class="session-live">
                              <span class="live-dot" /> Live
                            </span>
                          </Show>
                        }
                      >
                        <button
                          class="btn list-play"
                          onClick={(e) => {
                            e.stopPropagation();
                            props.onPlay(g());
                          }}
                        >
                          <Icon name="play" size={12} solid /> Play
                        </button>
                      </Show>
                    </div>
                  );
                }}
              </Show>
            );
          }}
        </Index>
      </div>
    </div>
  );
}
