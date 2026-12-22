import { Match, Switch } from "solid-js";
import { store } from "../store";
import { cardAspect } from "../theme";
import type { Density, GameView } from "../types";
import { GameCard, Tile } from "./GameCard";
import { GameList } from "./GameList";
import { VirtualGrid } from "./VirtualGrid";

const GRID_MIN: Record<Density, number> = { compact: 128, comfortable: 168, spacious: 220 };
const HERO_MIN: Record<Density, number> = { compact: 190, comfortable: 230, spacious: 300 };
const GAP: Record<Density, number> = { compact: 12, comfortable: 18, spacious: 24 };

/** Renders the visible games in the active view's layout (grid / list / hero). */
export function LibraryView(props: { onPlay: (g: GameView) => void }) {
  const density = () => store.layout().density;
  const resetKey = () => store.visible();
  const select = (id: number) => store.setSelectedId(id);

  return (
    <Switch>
      <Match when={store.layout().mode === "list"}>
        <GameList
          games={store.visible()}
          density={density()}
          selectedId={store.selectedId()}
          resetKey={resetKey()}
          onSelect={select}
          onPlay={props.onPlay}
        />
      </Match>
      <Match when={store.layout().mode === "hero"}>
        <VirtualGrid
          items={store.visible()}
          minWidth={HERO_MIN[density()]}
          ratio={10 / 19}
          metaHeight={0}
          gap={GAP[density()]}
          resetKey={resetKey()}
        >
          {(game) => (
            <Tile
              game={game()}
              selected={store.selectedId() === game().id}
              onSelect={() => select(game().id)}
              onPlay={() => props.onPlay(game())}
            />
          )}
        </VirtualGrid>
      </Match>
      <Match when={true}>
        <VirtualGrid
          items={store.visible()}
          minWidth={GRID_MIN[density()]}
          ratio={1 / cardAspect()}
          metaHeight={46}
          gap={GAP[density()]}
          resetKey={resetKey()}
        >
          {(game) => (
            <GameCard
              game={game()}
              selected={store.selectedId() === game().id}
              onSelect={() => select(game().id)}
              onPlay={() => props.onPlay(game())}
            />
          )}
        </VirtualGrid>
      </Match>
    </Switch>
  );
}
