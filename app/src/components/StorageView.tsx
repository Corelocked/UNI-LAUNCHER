import { ask } from "../dialogs";
import { For, Show, createMemo, createResource, createSignal } from "solid-js";
import { api } from "../api";
import { bytes, canOpenUpdate, placeholderArt, relativeTime, updateLabel } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { GameView, PlatformId, SourceView } from "../types";
import { TileArt } from "./GameCard";
import { Icon } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";

type SortMode = "size" | "date" | "title";

/** Normalize Windows drive prefixes (`d:/`, `D:/`, `d:\` -> `D:\`) so one drive is never duplicated. */
function normalizeDriveRoot(path: string | null | undefined): string | null {
  if (!path || path.length < 2) return null;
  const normalized = path.replace(/\//g, "\\");
  if (/^[a-zA-Z]:/.test(normalized)) {
    return `${normalized[0].toUpperCase()}:\\`;
  }
  return normalized.endsWith("\\") ? normalized : `${normalized}\\`;
}

function matchesDrive(dir: string | null | undefined, root: string): boolean {
  const dirRoot = normalizeDriveRoot(dir);
  return dirRoot !== null && dirRoot === root;
}

export function StorageView() {
  const [sort, setSort] = createSignal<SortMode>("size");
  const [drive, setDrive] = createSignal("");
  const [query, setQuery] = createSignal("");

  const [data, { refetch }] = createResource(async () => {
    try {
      return await api.storage();
    } catch (e) {
      store.toast(String(e), "error");
      return undefined;
    }
  });

  const copies = createMemo(() =>
    store
      .games()
      .filter((g) => !g.hidden)
      .flatMap((g) => g.sources.filter((s) => s.installed).map((s) => ({ game: g, source: s }))),
  );

  const updates = createMemo(() => copies().filter((row) => row.source.update));

  const drives = createMemo(() => {
    const rawEntries = Object.entries(data()?.drives ?? {});
    const sizes = data()?.sizes ?? {};

    // Merge duplicate drive keys caused by casing or slash differences (e.g. `d:/`, `D:/`, `D:\`).
    const merged = new Map<string, [number, number]>();
    for (const [rawRoot, space] of rawEntries) {
      const root = normalizeDriveRoot(rawRoot);
      if (root && !merged.has(root)) merged.set(root, space);
    }

    return [...merged.entries()]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([root, [free, total]]) => {
        const onDrive = copies().filter((r) => matchesDrive(r.source.install_dir, root));
        const byPlatform = new Map<PlatformId, number>();
        for (const r of onDrive) {
          const sz = sizes[r.source.id] ?? 0;
          if (sz > 0) byPlatform.set(r.source.platform, (byPlatform.get(r.source.platform) ?? 0) + sz);
        }
        const gamesBytes = [...byPlatform.values()].reduce((sum, v) => sum + v, 0);
        const used = Math.max(0, total - free);
        const clampedGames = Math.min(gamesBytes, used);
        const scale = gamesBytes > 0 ? clampedGames / gamesBytes : 1;
        const other = Math.max(0, used - clampedGames);
        const freePct = total > 0 ? (free / total) * 100 : 100;
        const otherPct = total > 0 ? (other / total) * 100 : 0;
        const health = freePct < 5 ? "critical" : freePct < 12 ? "low" : "ok";

        const segments = [...byPlatform.entries()]
          .sort(([, a], [, b]) => b - a)
          .map(([platform, rawBytes]) => {
            const segBytes = rawBytes * scale;
            return {
              platform,
              name: PLATFORMS[platform].name,
              color: PLATFORMS[platform].color,
              bytes: rawBytes,
              pct: total > 0 ? Math.max(1.2, (segBytes / total) * 100) : 0,
            };
          });

        return {
          root,
          free,
          total,
          gamesBytes: clampedGames,
          other,
          count: onDrive.length,
          segments,
          otherPct,
          health,
        };
      });
  });

  const totalGamesBytes = createMemo(() => {
    const sizes = data()?.sizes ?? {};
    return copies().reduce((sum, r) => sum + (sizes[r.source.id] ?? 0), 0);
  });

  const totalFreeBytes = createMemo(() => drives().reduce((sum, d) => sum + d.free, 0));

  const rows = createMemo(() => {
    const sizes = data()?.sizes ?? {};
    const q = query().trim().toLowerCase();
    const d = drive();
    return copies()
      .filter((row) => {
        if (d && !matchesDrive(row.source.install_dir, d)) return false;
        if (q && !row.game.title.toLowerCase().includes(q) && !PLATFORMS[row.source.platform].name.toLowerCase().includes(q)) {
          return false;
        }
        return true;
      })
      .sort(({ game: ga, source: a }, { game: gb, source: b }) => {
        if (sort() === "size") return (sizes[b.id] ?? -1) - (sizes[a.id] ?? -1) || ga.sort_title.localeCompare(gb.sort_title);
        if (sort() === "date") return (b.installed_at ?? 0) - (a.installed_at ?? 0) || ga.sort_title.localeCompare(gb.sort_title);
        return ga.sort_title.localeCompare(gb.sort_title);
      });
  });

  const maxRowSize = createMemo(() => {
    const sizes = data()?.sizes ?? {};
    return Math.max(1, ...rows().map((r) => sizes[r.source.id] ?? 0));
  });

  const busy = () => data.loading || store.scanning();

  async function refresh() {
    await store.rescan();
    await refetch();
  }

  async function uninstall(game: GameView, source: SourceView) {
    const yes = await ask(`Uninstall ${game.title} from ${PLATFORMS[source.platform].name}?`, {
      title: "Uninstall game",
      kind: "warning",
    });
    if (!yes) return;
    await store.act(() => api.uninstall(source.id), `Opened ${PLATFORMS[source.platform].name} uninstaller`);
  }

  return (
    <div class="stats-scroll">
      <div class="storage-wrap">
        <header class="storage-head">
          <div class="storage-title-group">
            <h1>Storage</h1>
            <span class="lib-count">
              <Show when={totalGamesBytes() > 0} fallback={<>{copies().length} installed game{copies().length === 1 ? "" : "s"}</>}>
                {bytes(totalGamesBytes())} · {copies().length} installed
              </Show>
              <Show when={drives().length > 0}>
                <> · {bytes(totalFreeBytes())} free across {drives().length} drive{drives().length === 1 ? "" : "s"}</>
              </Show>
              <Show when={updates().length === 0 && !data.loading}>
                <> · up to date</>
              </Show>
            </span>
          </div>
          <div class="storage-head-actions">
            <div class="search storage-search">
              <Icon name="search" size={15} />
              <input
                type="search"
                placeholder="Filter installs…"
                aria-label="Filter installed games"
                value={query()}
                onInput={(e) => setQuery(e.currentTarget.value)}
                onKeyDown={(e) => e.key === "Escape" && setQuery("")}
                spellcheck={false}
              />
              <Show when={query()}>
                <button class="search-clear" title="Clear filter" onClick={() => setQuery("")}>
                  <Icon name="close" size={13} />
                </button>
              </Show>
            </div>
            <button class="btn" disabled={busy()} onClick={refresh}>
              <span classList={{ spin: busy() }}>
                <Icon name="refresh" size={14} />
              </span>
              {data.loading ? "Measuring…" : "Refresh"}
            </button>
          </div>
        </header>

        {/* Drive overview cards with 3-segment capacity bars */}
        <Show when={drives().length > 0}>
          <section class="drive-grid" aria-label="Drives">
            <For each={drives()}>
              {(d) => {
                const active = () => drive() === d.root;
                return (
                  <button
                    class="drive-tile"
                    classList={{ active: active(), [`health-${d.health}`]: true }}
                    aria-pressed={active()}
                    onClick={() => setDrive(active() ? "" : d.root)}
                  >
                    <div class="drive-tile-top">
                      <span class="drive-name">
                        <Icon name="drive" size={16} />
                        <strong>{d.root}</strong>
                        <span class="muted">{bytes(d.total)}</span>
                      </span>
                      <span class="drive-free" classList={{ warn: d.health === "low", crit: d.health === "critical" }}>
                        {bytes(d.free)} free
                      </span>
                    </div>

                    <div class="drive-bar" aria-hidden="true">
                      <For each={d.segments}>
                        {(seg) => (
                          <span
                            class="drive-seg"
                            title={`${seg.name} · ${bytes(seg.bytes)}`}
                            style={{ width: `${seg.pct}%`, background: seg.color }}
                          />
                        )}
                      </For>
                      <Show when={d.otherPct > 0}>
                        <span
                          class="drive-seg-other"
                          title={`Other files · ${bytes(d.other)}`}
                          style={{ width: `${d.otherPct}%` }}
                        />
                      </Show>
                    </div>

                    <div class="drive-legend">
                      <For each={d.segments}>
                        {(seg) => (
                          <span>
                            <i style={{ background: seg.color }} /> {seg.name} {bytes(seg.bytes)}
                          </span>
                        )}
                      </For>
                      <span>
                        <i class="dot-other" /> Other {bytes(d.other)}
                      </span>
                      <span class="drive-count">
                        {d.count} {d.count === 1 ? "game" : "games"}
                      </span>
                    </div>
                  </button>
                );
              }}
            </For>
          </section>
        </Show>

        {/* Pending / downloading updates (only rendered when updates exist) */}
        <Show when={updates().length > 0}>
          <section class="storage-section">
            <header class="storage-section-head">
              <h2>
                Game updates <span class="storage-badge">{updates().length}</span>
              </h2>
            </header>
            <div class="storage-updates">
              <For each={updates()}>
                {({ game, source }) => {
                  const u = () => source.update!;
                  const pct = () =>
                    u().status === "downloading" && u().total && u().downloaded != null
                      ? Math.min(100, (u().downloaded! / u().total!) * 100)
                      : null;
                  return (
                    <div class="storage-update-row" classList={{ active: u().status === "downloading" }}>
                      <span class="storage-thumb" style={{ background: placeholderArt(game.title) }}>
                        <TileArt game={game} />
                      </span>
                      <div class="storage-update-main">
                        <div class="storage-update-title">
                          <button
                            class="session-title-btn"
                            onClick={() => {
                              store.setSelectedId(game.id, source.id);
                              store.navigate("library");
                            }}
                          >
                            {game.title}
                          </button>
                          <PlatformBadge platform={source.platform} size="sm" />
                        </div>
                        <span class="muted storage-update-status">{updateLabel(u())}</span>
                        <Show when={pct() != null}>
                          <span class="update-track">
                            <span class="update-fill" style={{ width: `${pct()}%` }} />
                          </span>
                        </Show>
                      </div>
                      <Show when={canOpenUpdate(source)}>
                        <button
                          class={u().status === "downloading" ? "btn" : "btn btn-primary"}
                          onClick={() => store.act(() => api.update(source.id))}
                        >
                          {u().status === "downloading" ? `View in ${PLATFORMS[source.platform].name}` : "Update"}
                        </button>
                      </Show>
                    </div>
                  );
                }}
              </For>
            </div>
          </section>
        </Show>

        {/* Installed games disk breakdown */}
        <section class="storage-section">
          <header class="storage-section-head">
            <div class="storage-list-title">
              <h2>Installed games</h2>
              <span class="muted">{rows().length}</span>
              <Show when={drive()}>
                <button class="chip active storage-drive-chip" onClick={() => setDrive("")} title="Clear drive filter">
                  {drive()}
                  <Icon name="close" size={12} />
                </button>
              </Show>
            </div>
            <select
              class="select storage-sort"
              aria-label="Sort installs"
              value={sort()}
              onChange={(e) => setSort(e.currentTarget.value as SortMode)}
            >
              <option value="size">Largest first</option>
              <option value="date">Recently detected</option>
              <option value="title">A–Z</option>
            </select>
          </header>

          <Show
            when={rows().length > 0}
            fallback={
              <p class="act-empty">
                {query() || drive()
                  ? "No installed games match this filter."
                  : "No installed games detected yet."}
              </p>
            }
          >
            <ul class="storage-list">
              <For each={rows()}>
                {({ game, source }) => {
                  const size = () => data()?.sizes[source.id];
                  const barPct = () => {
                    const s = size();
                    return s != null && s > 0 ? Math.max(2, (s / maxRowSize()) * 100) : 0;
                  };
                  return (
                    <li class="storage-row">
                      <span class="storage-thumb" style={{ background: placeholderArt(game.title) }}>
                        <TileArt game={game} />
                      </span>
                      <div class="storage-row-main">
                        <div class="storage-row-top">
                          <button
                            class="session-title-btn"
                            onClick={() => {
                              store.setSelectedId(game.id, source.id);
                              store.navigate("library");
                            }}
                          >
                            {game.title}
                          </button>
                          <span class="storage-row-meta muted">
                            <PlatformBadge platform={source.platform} size="sm" />
                            <span>{PLATFORMS[source.platform].name}</span>
                            <Show when={source.installed_at}>
                              <span>· detected {relativeTime(source.installed_at)}</span>
                            </Show>
                          </span>
                        </div>
                        <Show when={barPct() > 0}>
                          <span class="storage-size-track" aria-hidden="true">
                            <span
                              class="storage-size-fill"
                              style={{ width: `${barPct()}%`, background: PLATFORMS[source.platform].color }}
                            />
                          </span>
                        </Show>
                      </div>
                      <strong class="storage-size">
                        <Show when={size() != null} fallback={<span class="muted">{data.loading ? "…" : "—"}</span>}>
                          {bytes(size()!)}
                        </Show>
                      </strong>
                      <div class="storage-row-actions">
                        <button
                          class="icon-btn-flat"
                          title={source.install_dir ? `Open folder: ${source.install_dir}` : "Install folder unknown"}
                          disabled={!source.install_dir}
                          onClick={() => store.act(() => api.openFolder(source.id))}
                        >
                          <Icon name="folder" size={15} />
                        </button>
                        <Show when={source.can_uninstall}>
                          <button
                            class="icon-btn-flat storage-del"
                            title={`Uninstall ${game.title}`}
                            onClick={() => void uninstall(game, source)}
                          >
                            <Icon name="trash" size={15} />
                          </button>
                        </Show>
                      </div>
                    </li>
                  );
                }}
              </For>
            </ul>
          </Show>

          <p class="hint">Folder sizes exclude linked directories. Shared or inaccessible folders may not report a size.</p>
        </section>
      </div>
    </div>
  );
}
