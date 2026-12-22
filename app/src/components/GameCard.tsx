import { For, Show, createEffect, createSignal, on } from "solid-js";
import { artUrl, thumbUrl } from "../api";
import { duration, placeholderArt, updateLabel } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { GameView, PlatformId } from "../types";
import { Icon } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";

export function primarySource(game: GameView) {
  // Backend orders sources installed-first.
  return game.sources[0];
}

export function gamePlatforms(game: GameView): PlatformId[] {
  return [...new Set(game.sources.map((s) => s.platform))];
}

interface CardProps {
  game: GameView;
  selected: boolean;
  onSelect: () => void;
  onPlay: () => void;
}

function cardHandlers(props: CardProps) {
  // Handlers read props lazily: cards are recycled while scrolling, so the
  // game behind a card changes; reactive attributes live in the JSX.
  return {
    tabIndex: 0,
    role: "button" as const,
    onClick: () => props.onSelect(),
    onDblClick: () => props.onPlay(),
    onKeyDown: (e: KeyboardEvent) => {
      if (e.key === "Enter") props.onPlay();
      else if (e.key === " ") {
        e.preventDefault();
        props.onSelect();
      }
    },
  };
}

function PlayOrState(props: CardProps) {
  return (
    <Show when={!store.playing().has(props.game.id)} fallback={<span class="card-live"><span class="live-dot" /> Playing</span>}>
    <Show
      when={props.game.installed}
      fallback={<span class="card-state">{props.game.sources.some((s) => s.can_install) ? "Not installed" : "Unavailable"}</span>}
    >
      <button
        class="card-play"
        title="Play"
        onClick={(e) => {
          e.stopPropagation();
          props.onPlay();
        }}
      >
        <Icon name="play" size={16} solid />
      </button>
    </Show>
    </Show>
  );
}

/**
 * Image with a placeholder underneath; the image fades in once decoded.
 * `fallback` is tried when `src` fails (e.g. a thumbnail not generated yet).
 */
export function Art(props: {
  src: string | undefined;
  fallback?: string;
  title: string;
  class?: string;
  fit?: "cover" | "contain";
}) {
  const [loaded, setLoaded] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  createEffect(
    on(
      () => props.src,
      () => {
        setLoaded(false);
        setFailed(false);
      },
      { defer: true },
    ),
  );
  const src = () => (failed() && props.fallback ? props.fallback : props.src);
  return (
    <Show when={src()}>
      <img
        class={`art-img ${props.class ?? ""}`}
        classList={{ loaded: loaded() }}
        src={src()}
        alt=""
        loading="lazy"
        decoding="async"
        draggable={false}
        style={{ "object-fit": props.fit ?? "cover" }}
        onLoad={() => setLoaded(true)}
        onError={() => {
          setLoaded(false);
          if (props.fallback && !failed()) setFailed(true);
        }}
      />
    </Show>
  );
}

/** Landscape art for a tile: the hero, or the box art over a blurred fill of itself. */
export function TileArt(props: { game: GameView }) {
  return (
    <Show
      when={props.game.hero}
      fallback={
        <Show when={props.game.cover}>
          <Art src={artUrl(props.game.cover)} title="" class="art-fill" />
          <Art src={artUrl(props.game.cover)} title={props.game.title} class="art-poster" fit="contain" />
        </Show>
      }
    >
      <Art src={thumbUrl(props.game.hero)} fallback={artUrl(props.game.hero)} title={props.game.title} />
    </Show>
  );
}

/** Portrait box-art card (grid layout). */
export function GameCard(props: CardProps) {
  return (
    <div
      class="card"
      classList={{ selected: props.selected, uninstalled: !props.game.installed }}
      aria-label={props.game.title}
      {...cardHandlers(props)}
    >
      <div class="card-art" style={{ background: placeholderArt(props.game.title) }}>
        <Show when={!props.game.cover}>
          <span class="card-art-title">{props.game.title}</span>
        </Show>
        <Art src={artUrl(props.game.cover)} title={props.game.title} />
        <div class="card-badges">
          <For each={gamePlatforms(props.game)}>{(p) => <PlatformBadge platform={p} size="md" />}</For>
        </div>
        <Show when={props.game.favorite}>
          <span class="card-fav" title="Favorite">★</span>
        </Show>
        <PlayOrState {...props} />
      </div>
      <div class="card-meta">
        <div class="card-title" title={props.game.title}>
          {props.game.title}
        </div>
        <div class="card-sub">{primarySource(props.game)?.subtitle ?? "\u00a0"}</div>
      </div>
    </div>
  );
}

/** "Steam · 42 h" style line: where the game lives plus the most useful detail. */
export function gameLine(game: GameView): string {
  const s = primarySource(game);
  if (!s) return "";
  const detail = s.subtitle ?? (game.playtime_secs ? duration(game.playtime_secs) : null);
  return detail ? `${PLATFORMS[s.platform].name} · ${detail}` : PLATFORMS[s.platform].name;
}

/** Wide key-art tile with the title over the image (tiles layout and Home). */
export function Tile(props: CardProps & { home?: boolean }) {
  return (
    <div
      class="card tile"
      classList={{ selected: props.selected, uninstalled: !props.game.installed, "tile-home": props.home }}
      aria-label={props.game.title}
      {...cardHandlers(props)}
    >
      <div class="card-art tile-art" style={{ background: placeholderArt(props.game.title) }}>
        <TileArt game={props.game} />
        <div class="tile-shade" />
        <div class="tile-text">
          <span class="tile-title">{props.game.title}</span>
          <Show when={!props.home}>
            <span class="tile-sub">{gameLine(props.game)}</span>
          </Show>
        </div>
        <div class="card-badges">
          <For each={gamePlatforms(props.game)}>{(p) => <PlatformBadge platform={p} size="sm" />}</For>
        </div>
        <Show when={props.game.favorite}>
          <span class="card-fav" title="Favorite">★</span>
        </Show>
        <Show when={props.game.sources.find((s) => s.update)?.update}>
          {(u) => (
            <span class="card-update" classList={{ active: u().status === "downloading" }} title={updateLabel(u())}>
              {u().status === "downloading" ? "Updating" : "Update"}
            </span>
          )}
        </Show>
        <Show when={!props.home}>
          <PlayOrState {...props} />
        </Show>
        <Show when={props.home && store.playing().has(props.game.id)}>
          <span class="card-live">
            <span class="live-dot" /> Playing
          </span>
        </Show>
      </div>
    </div>
  );
}
