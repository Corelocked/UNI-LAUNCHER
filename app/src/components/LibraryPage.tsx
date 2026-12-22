import { ask } from "@tauri-apps/plugin-dialog";
import { For, Show, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import { api } from "../api";
import { PLATFORMS, PLATFORM_ORDER } from "../platforms";
import { store } from "../store";
import type { CollectionView, Density, GameView, LayoutMode, PlatformId, SortKey } from "../types";
import { DetailPanel } from "./DetailPanel";
import { Icon, type IconName } from "./Icon";
import { LibraryView } from "./LibraryView";
import { PlatformBadge } from "./PlatformBadge";

const MODES: { id: LayoutMode; icon: IconName; label: string }[] = [
  { id: "list", icon: "list", label: "List" },
  { id: "grid", icon: "grid", label: "Covers" },
  { id: "hero", icon: "tiles", label: "Tiles" },
];

/** Inline text field used for creating and renaming collections. */
function NameInput(props: { initial: string; onDone: (name: string | null) => void }) {
  let done = false;
  const finish = (value: string | null) => {
    if (done) return;
    done = true;
    props.onDone(value?.trim() ? value.trim() : null);
  };
  return (
    <input
      class="tab-input"
      value={props.initial}
      maxLength={80}
      placeholder="Collection name"
      ref={(el) => queueMicrotask(() => (el.focus(), el.select()))}
      onKeyDown={(e) => {
        if (e.key === "Enter") finish(e.currentTarget.value);
        else if (e.key === "Escape") finish(null);
      }}
      onBlur={(e) => finish(e.currentTarget.value)}
    />
  );
}

/** Sort, installed-only and density, in a small popover. */
function FilterMenu() {
  const [open, setOpen] = createSignal(false);
  let root!: HTMLDivElement;
  onMount(() => {
    const onDown = (e: PointerEvent) => {
      if (open() && !root.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("pointerdown", onDown);
    onCleanup(() => window.removeEventListener("pointerdown", onDown));
  });
  const active = () => !store.installedOnly() || store.sort() !== "recent";
  return (
    <div class="popover-wrap" ref={root}>
      <button
        class="square-btn"
        classList={{ active: open() || active() }}
        title="Sort and filter"
        onClick={() => setOpen(!open())}
      >
        <Icon name="sliders" />
      </button>
      <Show when={open()}>
        <div class="popover">
          <label class="toggle">
            <input
              type="checkbox"
              checked={store.installedOnly()}
              onChange={(e) => store.setInstalledOnly(e.currentTarget.checked)}
            />
            Installed only
          </label>
          <label>
            <span>Sort by</span>
            <select
              class="select"
              value={store.sort()}
              disabled={!!store.query().trim()}
              title={store.query().trim() ? "Search results are ordered by relevance" : undefined}
              onChange={(e) => store.setSort(e.currentTarget.value as SortKey)}
            >
              <option value="recent">Recently played</option>
              <option value="playtime">Most played</option>
              <option value="az">A–Z</option>
            </select>
          </label>
          <label>
            <span>Density</span>
            <select
              class="select"
              value={store.layout().density}
              onChange={(e) => store.setLayout({ density: e.currentTarget.value as Density })}
            >
              <option value="compact">Compact</option>
              <option value="comfortable">Comfortable</option>
              <option value="spacious">Spacious</option>
            </select>
          </label>
        </div>
      </Show>
    </div>
  );
}

export function LibraryPage(props: { loaded: boolean; onPlay: (g: GameView) => void; onAddGame: () => void }) {
  let searchInput!: HTMLInputElement;
  const [creating, setCreating] = createSignal(false);
  const [renaming, setRenaming] = createSignal<number | null>(null);

  onMount(() => {
    // "/" or Ctrl+F focuses search from anywhere that isn't already a text field.
    const onKey = (e: KeyboardEvent) => {
      if (store.page() !== "library") return;
      const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
      if ((e.key === "/" && !typing) || (e.key === "f" && e.ctrlKey)) {
        e.preventDefault();
        searchInput.focus();
        searchInput.select();
      }
    };
    window.addEventListener("keydown", onKey);
    onCleanup(() => window.removeEventListener("keydown", onKey));
  });

  const shownPlatforms = createMemo(() => {
    const counts = store.platformCounts();
    const found = new Set(store.scanReport().filter((r) => r.client_found).map((r) => r.platform));
    return PLATFORM_ORDER.filter((p) => (counts.get(p) ?? 0) > 0 || found.has(p));
  });

  const warnings = createMemo(() =>
    store
      .scanReport()
      .flatMap((r) => [
        ...(r.error ? [`${PLATFORMS[r.platform].name}: scan failed: ${r.error}`] : []),
        ...r.warnings.map((w) => `${PLATFORMS[r.platform].name}: ${w}`),
      ]),
  );

  const pick = (p: PlatformId) => store.setPlatformFilter(store.platformFilter() === p ? null : p);
  const installedCount = createMemo(() => store.games().filter((g) => g.installed && !g.hidden).length);

  async function create(name: string | null) {
    setCreating(false);
    if (!name) return;
    try {
      const id = await api.createCollection(name);
      await store.refresh();
      store.setView(`collection:${id}`);
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  async function rename(c: CollectionView, name: string | null) {
    setRenaming(null);
    if (name && name !== c.name) await store.act(() => api.renameCollection(c.id, name));
  }

  async function remove(c: CollectionView) {
    const yes = await ask(`Delete the collection "${c.name}"? The games stay in your library.`, {
      title: "Delete collection",
      kind: "warning",
    });
    if (!yes) return;
    if (store.view() === `collection:${c.id}`) store.setView("all");
    await store.act(() => api.deleteCollection(c.id));
  }

  const Tab = (p: { id: string; label: string; count?: number }) => (
    <button
      role="tab"
      class="tab"
      aria-selected={store.view() === p.id}
      classList={{ active: store.view() === p.id }}
      onClick={() => store.setView(p.id)}
    >
      {p.label}
      <Show when={p.count !== undefined}>
        <span class="tab-count">{p.count}</span>
      </Show>
    </button>
  );

  return (
    <section class="library">
      <div class="library-main">
        <header class="page-head">
          <div>
            <h1>Library</h1>
            <p>
              {installedCount()} installed · {store.games().length} in total across your launchers
              <Show when={store.scanning()}> · scanning…</Show>
            </p>
          </div>
          <button class="btn btn-primary" onClick={props.onAddGame}>
            <Icon name="plus" size={16} /> Add game
          </button>
        </header>

        <div class="tabs-row">
          <div class="tabbar" role="tablist">
            <Tab id="all" label="All" />
            <Tab id="favorites" label="Favorites" />
            <For each={store.collections()}>
              {(c) => (
                <Show when={renaming() !== c.id} fallback={<NameInput initial={c.name} onDone={(n) => rename(c, n)} />}>
                  <span class="tab-wrap" onDblClick={() => setRenaming(c.id)} title="Double-click to rename">
                    <Tab id={`collection:${c.id}`} label={c.name} count={c.count} />
                    <Show when={store.view() === `collection:${c.id}`}>
                      <button class="tab-tool" title="Rename" onClick={() => setRenaming(c.id)}>
                        <Icon name="edit" size={14} />
                      </button>
                      <button class="tab-tool" title="Delete collection" onClick={() => remove(c)}>
                        <Icon name="trash" size={14} />
                      </button>
                    </Show>
                  </span>
                </Show>
              )}
            </For>
            <Show when={creating()}>
              <NameInput initial="" onDone={create} />
            </Show>
            <button class="tab tab-add" title="New collection" onClick={() => setCreating(true)}>
              <Icon name="plus" size={15} />
            </button>
            <Tab id="hidden" label="Hidden" />
          </div>

          <div class="tools">
            <div class="search">
              <Icon name="search" size={16} />
              <input
                ref={searchInput}
                type="search"
                placeholder="Search games"
                value={store.query()}
                onInput={(e) => store.search(e.currentTarget.value)}
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    store.search("");
                    e.currentTarget.blur();
                  }
                }}
                spellcheck={false}
              />
            </div>
            <FilterMenu />
            <div class="segmented" role="radiogroup" aria-label="Layout">
              <For each={MODES}>
                {(m) => (
                  <button
                    role="radio"
                    aria-checked={store.layout().mode === m.id}
                    classList={{ active: store.layout().mode === m.id }}
                    title={m.label}
                    onClick={() => store.setLayout({ mode: m.id })}
                  >
                    <Icon name={m.icon} size={16} />
                  </button>
                )}
              </For>
            </div>
          </div>
        </div>

        <div class="chips-row">
          <span class="chips-label">Launchers</span>
          <For each={shownPlatforms()}>
            {(p) => (
              <button class="chip" classList={{ active: store.platformFilter() === p }} onClick={() => pick(p)}>
                <PlatformBadge platform={p} />
                {PLATFORMS[p].name}
                <span class="chip-count">{store.platformCounts().get(p) ?? 0}</span>
              </button>
            )}
          </For>
          <Show when={warnings().length > 0}>
            <details class="scan-warnings">
              <summary>
                <Icon name="warning" size={14} /> {warnings().length} scan notice{warnings().length > 1 ? "s" : ""}
              </summary>
              <ul>
                <For each={warnings()}>{(w) => <li>{w}</li>}</For>
              </ul>
            </details>
          </Show>
        </div>

        <div class="library-grid">
          <Show
            when={store.visible().length > 0}
            fallback={
              <div class="empty">
                <Show when={props.loaded} fallback={<p>Loading library…</p>}>
                  <Show
                    when={store.query().trim()}
                    fallback={
                      <>
                        <p>No games here yet.</p>
                        <p class="muted">
                          {store.scanning()
                            ? "Scanning your launchers…"
                            : store.view().startsWith("collection:")
                              ? "Add games to this collection from their detail panel."
                              : "Try Rescan, clear filters, link an account, or add a game manually."}
                        </p>
                      </>
                    }
                  >
                    <p>No games match “{store.query()}”.</p>
                  </Show>
                </Show>
              </div>
            }
          >
            <LibraryView onPlay={props.onPlay} />
          </Show>
        </div>
      </div>

      <Show when={store.selected()}>{(game) => <DetailPanel game={game()} />}</Show>
    </section>
  );
}
