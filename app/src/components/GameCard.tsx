import { For, Show, createSignal } from "solid-js";
import { artUrl, thumbUrl } from "../api";
import { duration, placeholderArt, updateLabel } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { GameView, PlatformId } from "../types";
import { Icon } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";

export function primarySource(game: GameView) {
  // The library ranks installed copies first and honors the preferred copy within each group.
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

/** Unified top-right status strip: Playing, Update, and Favorite never overlap. */
function CardStatusRow(props: { game: GameView }) {
  const isPlaying = () => store.playing().has(props.game.id);
  const update = () => props.game.sources.find((s) => s.update)?.update;
  const job = () => props.game.sources.map((s) => store.updateJobs().get(s.id)).find((j) => j);
  const updating = () => update()?.status === "downloading" || (!!job() && job()!.phase !== "paused" && job()!.phase !== "failed");
  const progress = () => {
    const from = job() ?? update();
    return updating() && from?.total && from.downloaded != null ? ` ${Math.floor((from.downloaded / from.total) * 100)}%` : "";
  };
  return (
    <Show when={isPlaying() || update() || props.game.favorite}>
      <div class="card-status-row">
        <Show when={isPlaying()}>
          <span class="card-live">
            <span class="live-dot" /> Playing
          </span>
        </Show>
        <Show when={!isPlaying() && update()}>
          {(u) => (
            <span class="card-update" classList={{ active: updating() }} title={updateLabel(u())}>
              {updating() ? `Updating${progress()}` : "Update"}
            </span>
          )}
        </Show>
        <Show when={props.game.favorite}>
          <span class="card-fav" title="Favorite">
            <Icon name="star" size={12} solid />
          </span>
        </Show>
      </div>
    </Show>
  );
}

function PlayOrState(props: CardProps) {
  return (
    <Show when={!store.playing().has(props.game.id)}>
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
          <Icon name="play" size={15} solid />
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
  onError?: () => void;
}) {
  // Rescans replace game objects. Only a new image URL should reset the
  // load state, since the webview won't fire load again for an unchanged src.
  return (
    <Show keyed when={props.src}>
      {(src) => {
        const [loaded, setLoaded] = createSignal(false);
        const [failed, setFailed] = createSignal(false);
        return (
          <img
            class={`art-img ${props.class ?? ""}`}
            classList={{ loaded: loaded() }}
            alt=""
            loading="lazy"
            decoding="async"
            draggable={false}
            style={{ "object-fit": props.fit ?? "cover" }}
            onLoad={() => setLoaded(true)}
            onError={() => {
              setLoaded(false);
              if (props.fallback && props.fallback !== src && !failed()) setFailed(true);
              else props.onError?.();
            }}
            src={failed() && props.fallback ? props.fallback : src}
          />
        );
      }}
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

/** "Steam · 42 h" style line: where the game lives plus the most useful detail. */
export function gameLine(game: GameView): string {
  const s = primarySource(game);
  if (!s) return "";
  const access = s.access === "subscription" ? "Subscription" : s.owned || s.access === "owned" ? "Owned" : null;
  const detail = s.subtitle ?? (game.playtime_secs ? duration(game.playtime_secs) : access);
  return detail ? `${PLATFORMS[s.platform].name} · ${detail}` : PLATFORMS[s.platform].name;
}

/** Portrait box-art card (Covers layout). */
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
          <For each={gamePlatforms(props.game)}>{(p) => <PlatformBadge platform={p} size="sm" />}</For>
        </div>
        <CardStatusRow game={props.game} />
        <PlayOrState {...props} />
      </div>
      <div class="card-meta">
        <div class="card-title" title={props.game.title}>
          {props.game.title}
        </div>
        <div class="card-sub">{gameLine(props.game) || "\u00a0"}</div>
      </div>
    </div>
  );
}

/** Wide key-art tile with the title over the image (Tiles layout and Home). */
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
        <CardStatusRow game={props.game} />
        <Show when={!props.home}>
          <PlayOrState {...props} />
        </Show>
      </div>
    </div>
  );
}
