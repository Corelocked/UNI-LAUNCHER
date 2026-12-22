import { For, Show, createMemo, createResource, createSignal, onCleanup, onMount } from "solid-js";
import { api } from "../api";
import { duration, placeholderArt } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { GameView } from "../types";
import { TileArt, primarySource } from "./GameCard";
import { Icon } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";

export function QuickLaunch(props: { play: (game: GameView) => void }) {
  const [query, setQuery] = createSignal("");
  const [index, setIndex] = createSignal(0);
  const [matches] = createResource(query, async (q) => {
    if (!q.trim()) return [];
    try {
      return await api.search(q);
    } catch (e) {
      store.toast(String(e), "error");
      return [];
    }
  });

  const results = createMemo(() => {
    const games = new Map(store.games().map((g) => [g.id, g]));
    const list = query().trim() ? (matches() ?? []).map((id) => games.get(id)) : store.recent();
    return list
      .filter((g): g is GameView => !!g && !g.hidden && (g.installed || !!primarySource(g)?.exe_override))
      .slice(0, 8);
  });

  let input!: HTMLInputElement;
  const close = () => store.setQuick(false);

  onMount(() => {
    input.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        close();
      }
    };
    window.addEventListener("keydown", onKey, true);
    onCleanup(() => window.removeEventListener("keydown", onKey, true));
  });

  function launch(game?: GameView) {
    if (!game || matches.loading || store.playing().has(game.id)) return;
    close();
    props.play(game);
  }

  return (
    <div class="modal-backdrop" onClick={(e) => e.target === e.currentTarget && close()}>
      <div
        class="modal quick"
        role="dialog"
        aria-label="Quick launch"
        onKeyDown={(e) => {
          if (e.key === "Enter" && e.target === input) {
            e.preventDefault();
            launch(results()[index()]);
          } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            const n = results().length || 1;
            setIndex((i) => (i + (e.key === "ArrowDown" ? 1 : -1) + n) % n);
          }
        }}
      >
        <div class="quick-search">
          <Icon name="search" size={16} />
          <input
            ref={input}
            type="search"
            placeholder="Launch an installed game…"
            aria-label="Search installed games"
            value={query()}
            spellcheck={false}
            onInput={(e) => {
              setQuery(e.currentTarget.value);
              setIndex(0);
            }}
          />
          <Show when={query()}>
            <button
              type="button"
              class="search-clear"
              title="Clear search"
              onClick={() => {
                setQuery("");
                setIndex(0);
                input.focus();
              }}
            >
              <Icon name="close" size={13} />
            </button>
          </Show>
          <kbd class="quick-kbd">Esc</kbd>
        </div>

        <div class="quick-list" role="listbox" aria-label="Installed games">
          <Show
            when={results().length > 0}
            fallback={
              <div class="quick-empty">
                {matches.loading ? "Searching…" : "No installed games found."}
              </div>
            }
          >
            <For each={results()}>
              {(g, i) => {
                const src = () => primarySource(g);
                const live = () => store.playing().has(g.id);
                return (
                  <button
                    type="button"
                    role="option"
                    aria-selected={i() === index()}
                    class="quick-item"
                    classList={{ active: i() === index(), playing: live() }}
                    disabled={live()}
                    onMouseEnter={() => setIndex(i())}
                    onClick={() => launch(g)}
                  >
                    <span class="quick-thumb" style={{ background: placeholderArt(g.title) }}>
                      <TileArt game={g} />
                    </span>
                    <span class="quick-main">
                      <span class="quick-title">{g.title}</span>
                      <span class="quick-sub">
                        <PlatformBadge platform={src().platform} size="sm" />
                        <span>{PLATFORMS[src().platform].name}</span>
                        <Show when={g.playtime_secs}>
                          <span>· {duration(g.playtime_secs)}</span>
                        </Show>
                      </span>
                    </span>
                    <Show
                      when={live()}
                      fallback={
                        <Show when={i() === index()}>
                          <span class="quick-enter">
                            <Icon name="play" size={11} solid /> Launch
                          </span>
                        </Show>
                      }
                    >
                      <span class="session-live">
                        <span class="live-dot" /> Playing
                      </span>
                    </Show>
                  </button>
                );
              }}
            </For>
          </Show>
        </div>

        <footer class="quick-foot">
          <span><kbd class="quick-kbd">↑</kbd> <kbd class="quick-kbd">↓</kbd> Navigate</span>
          <span><kbd class="quick-kbd">Enter</kbd> Launch</span>
          <span><kbd class="quick-kbd">Esc</kbd> Close</span>
        </footer>
      </div>
    </div>
  );
}
