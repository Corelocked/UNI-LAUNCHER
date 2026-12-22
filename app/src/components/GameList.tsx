import { createVirtualizer } from "@tanstack/solid-virtual";
import { For, Index, Show, createEffect, on } from "solid-js";
import { artUrl } from "../api";
import { duration, placeholderArt, relativeTime } from "../format";
import type { Density, GameView } from "../types";
import { Art, gamePlatforms, primarySource } from "./GameCard";
import { PlatformBadge } from "./PlatformBadge";

const ROW_H: Record<Density, number> = { compact: 44, comfortable: 60, spacious: 84 };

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
    paddingStart: 8,
    paddingEnd: 24,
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
                {(g) => (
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
                      <span>
                        <Show when={g().favorite}>
                          <span class="list-fav">★ </span>
                        </Show>
                        {g().title}
                      </span>
                      <Show when={props.density !== "compact"}>
                        <small>{primarySource(g())?.subtitle ?? (g().installed ? "Installed" : "Not installed")}</small>
                      </Show>
                    </div>
                    <div class="list-badges">
                      <For each={gamePlatforms(g())}>{(p) => <PlatformBadge platform={p} />}</For>
                    </div>
                    <span class="muted">{relativeTime(g().last_played)}</span>
                    <span class="muted">{duration(g().playtime_secs)}</span>
                    <Show when={g().installed}>
                      <button
                        class="btn list-play"
                        onClick={(e) => {
                          e.stopPropagation();
                          props.onPlay(g());
                        }}
                      >
                        ▶ Play
                      </button>
                    </Show>
                  </div>
                )}
              </Show>
            );
          }}
        </Index>
      </div>
    </div>
  );
}
