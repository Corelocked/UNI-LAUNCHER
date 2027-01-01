import { open } from "@tauri-apps/plugin-dialog";
import { ask } from "../dialogs";
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { Portal } from "solid-js/web";
import { api, joinArgs, splitArgs } from "../api";
import { useClock } from "../clock";
import { duration, elapsed, placeholderArt, relativeTime } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { GameView, SourceView } from "../types";
import { ArtworkDialog } from "./ArtworkDialog";
import { TileArt, gameLine } from "./GameCard";
import { Icon } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";
import { SavesSection } from "./SavesSection";
import { UpdateStatus } from "./UpdateStatus";

export function launchLabel(source: SourceView): string {
  const name = PLATFORMS[source.platform].name;
  if (!source.installed && !source.exe_override) return source.can_install ? `Install on ${name}` : "Not installed";
  const caps = store.platforms().find((p) => p.platform === source.platform)?.capabilities;
  if (caps?.launch_granularity === "client_only" && !source.exe_override) return `Open ${name}`;
  return "Play";
}

/** Searchable picker for merging another library entry into this one. */
function MergePicker(props: { game: GameView; onDone: () => void }) {
  const [q, setQ] = createSignal("");
  const candidates = createMemo(() => {
    const needle = q().trim().toLowerCase();
    return store
      .games()
      .filter((g) => g.id !== props.game.id && (!needle || g.title.toLowerCase().includes(needle)))
      .slice(0, 30);
  });

  async function merge(other: GameView) {
    const yes = await ask(
      `Merge "${other.title}" into "${props.game.title}"? Its platform copies become sources of this game. You can split them apart again later.`,
      { title: "Merge games", kind: "info" },
    );
    if (!yes) return;
    props.onDone();
    await store.act(() => api.merge(props.game.id, other.id), "Merged");
  }

  return (
    <div class="merge-picker">
      <input
        type="search"
        placeholder="Find the duplicate entry…"
        value={q()}
        onInput={(e) => setQ(e.currentTarget.value)}
        ref={(el) => queueMicrotask(() => el.focus())}
        spellcheck={false}
      />
      <div class="merge-list">
        <For each={candidates()} fallback={<p class="hint">No matching games.</p>}>
          {(g) => (
            <button class="merge-item" onClick={() => merge(g)}>
              <span class="merge-title">{g.title}</span>
              <span class="merge-badges">
                <For each={[...new Set(g.sources.map((s) => s.platform))]}>
                  {(p) => <PlatformBadge platform={p} />}
                </For>
              </span>
            </button>
          )}
        </For>
      </div>
      <button class="btn" onClick={props.onDone}>
        Cancel
      </button>
    </div>
  );
}

export function DetailPanel(props: { game: GameView }) {
  const now = useClock();
  const { sourceId, setSourceId } = store;
  const [merging, setMerging] = createSignal(false);
  const [editingArt, setEditingArt] = createSignal(false);
  const [menuOpen, setMenuOpen] = createSignal(false);
  let menuRoot: HTMLDivElement | undefined;

  onMount(() => {
    const onDown = (e: PointerEvent) => {
      if (menuOpen() && menuRoot && !menuRoot.contains(e.target as Node)) setMenuOpen(false);
    };
    window.addEventListener("pointerdown", onDown);
    onCleanup(() => window.removeEventListener("pointerdown", onDown));
  });

  // Default to the first (installed-first) source whenever another game is selected.
  createEffect(
    on(
      () => props.game.id,
      () => {
        setMerging(false);
        setEditingArt(false);
        setMenuOpen(false);
      },
    ),
  );

  const source = createMemo(() => props.game.sources.find((s) => s.id === sourceId()) ?? props.game.sources[0]);
  const caps = () => store.platforms().find((p) => p.platform === source()?.platform)?.capabilities;
  const runnable = (s: SourceView) => s.installed || !!s.exe_override;
  const actionable = (s: SourceView) => runnable(s) || s.can_install;
  const isManualOnly = () => props.game.sources.every((s) => s.platform === "manual");

  const [args, setArgs] = createSignal("");
  const [exe, setExe] = createSignal("");
  createEffect(
    on(source, (s) => {
      setArgs(joinArgs(s?.extra_args ?? []));
      setExe(s?.exe_override ?? "");
    }),
  );
  const dirty = () =>
    !!source() && (args() !== joinArgs(source()!.extra_args) || exe() !== (source()!.exe_override ?? ""));
  const argsEnabled = () => !!source()?.accepts_args || exe().trim() !== "";

  async function browseExe() {
    const picked = await open({ multiple: false, filters: [{ name: "Programs", extensions: ["exe", "bat", "cmd", "lnk"] }] });
    if (typeof picked === "string") setExe(picked);
  }

  async function uninstall(s: SourceView) {
    const yes = await ask(`Uninstall ${props.game.title} from ${PLATFORMS[s.platform].name}?`, {
      title: "Uninstall",
      kind: "warning",
    });
    if (yes) await store.act(() => api.uninstall(s.id), `Opened ${PLATFORMS[s.platform].name} uninstaller`);
  }

  async function split(s: SourceView) {
    const yes = await ask(
      `Split the ${PLATFORMS[s.platform].name} copy into its own library entry? Use this when two different games were grouped together.`,
      { title: "Split", kind: "info" },
    );
    if (yes) await store.act(() => api.split(s.id), "Split into a separate entry");
  }

  async function removeManual() {
    const yes = await ask(`Remove ${props.game.title} from the library? The game files are not touched.`, {
      title: "Remove game",
      kind: "warning",
    });
    if (yes) {
      store.setSelectedId(null);
      await store.act(() => api.removeManual(props.game.id), "Removed");
    }
  }

  function toggleCollection(id: number, member: boolean) {
    void store.act(() => api.setCollectionMember(id, props.game.id, member));
  }

  return (
    <aside class="detail">
      <div class="detail-scroll">
        <div class="detail-hero" style={{ background: placeholderArt(props.game.title) }}>
          <TileArt game={props.game} />
          <Show when={source()}>
            {(s) => (
              <span class="detail-tag">
                <PlatformBadge platform={s().platform} />
                {PLATFORMS[s().platform].name}
              </span>
            )}
          </Show>
          <div class="detail-hero-actions">
            <div class="popover-wrap" ref={menuRoot}>
              <button class="detail-hero-btn" title="More actions" onClick={() => setMenuOpen(!menuOpen())}>
                <Icon name="more" size={16} />
              </button>
              <Show when={menuOpen()}>
                <div class="popover popover-menu">
                  <button
                    onClick={() => {
                      setMenuOpen(false);
                      setEditingArt(true);
                    }}
                  >
                    <Icon name="image" size={15} /> Edit artwork
                  </button>
                  <button
                    onClick={() => {
                      setMenuOpen(false);
                      void store.act(() => api.setHidden(props.game.id, !props.game.hidden));
                    }}
                  >
                    <Icon name={props.game.hidden ? "eye" : "eyeOff"} size={15} />
                    {props.game.hidden ? "Unhide game" : "Hide game"}
                  </button>
                  <Show when={source()?.can_uninstall && source()?.installed}>
                    <button
                      class="menu-danger"
                      onClick={() => {
                        setMenuOpen(false);
                        void uninstall(source()!);
                      }}
                    >
                      <Icon name="trash" size={15} /> Uninstall
                    </button>
                  </Show>
                  <Show when={isManualOnly()}>
                    <button
                      class="menu-danger"
                      onClick={() => {
                        setMenuOpen(false);
                        void removeManual();
                      }}
                    >
                      <Icon name="trash" size={15} /> Remove from library
                    </button>
                  </Show>
                </div>
              </Show>
            </div>
            <button class="detail-hero-btn detail-close" title="Close (Esc)" onClick={() => store.setSelectedId(null)}>
              <Icon name="close" size={15} />
            </button>
          </div>
        </div>

        <div class="detail-body">
          <div class="detail-heading">
            <h2 class="detail-title">{props.game.title}</h2>
            <p class="detail-sub">{gameLine(props.game)}</p>
          </div>

          <Show when={store.playing().get(props.game.id)}>
            {(l) => (
              <div class="now-playing-chip">
                <span class="live-dot" aria-hidden="true" />
                Playing now · {elapsed(l().started_at, now())}
              </div>
            )}
          </Show>

          <Show when={props.game.sources.length > 1}>
            <div class="section-label">Play using</div>
            <div class="source-list">
              <For each={props.game.sources}>
                {(s) => (
                  <div class="source-row">
                    <button
                      class="source-chip"
                      classList={{ active: s.id === source()?.id, missing: !s.installed }}
                      onClick={() => setSourceId(s.id)}
                    >
                      <PlatformBadge platform={s.platform} size="md" />
                      <span class="source-chip-text">
                        <span>{PLATFORMS[s.platform].name}</span>
                        <small>
                          {s.installed ? (s.subtitle ?? "Installed") : "Not installed"}
                          {s.access === "subscription" ? " · Subscription" : s.owned || s.access === "owned" ? " · Owned" : ""}
                          {props.game.preferred_source === s.id ? " · Preferred" : ""}
                        </small>
                      </span>
                    </button>
                    <button class="icon-btn-flat" title={props.game.preferred_source === s.id ? "Clear preferred copy" : "Make preferred copy"}
                      aria-pressed={props.game.preferred_source === s.id}
                      onClick={() => {
                        setSourceId(null);
                        void store.edit(props.game.id, { kind: "prefer", source: props.game.preferred_source === s.id ? null : s.id });
                      }}>
                      <Icon name="star" size={15} solid={props.game.preferred_source === s.id} />
                    </button>
                    <button class="icon-btn-flat" title="Split into a separate entry" onClick={() => split(s)}>
                      <Icon name="split" size={15} />
                    </button>
                  </div>
                )}
              </For>
            </div>
          </Show>

          <Show when={source()}>
            {(s) => (
              <>
                <Show when={runnable(s()) && caps()?.launch_granularity === "client_only" && !s().exe_override}>
                  <p class="hint">
                    {PLATFORMS[s().platform].name} has no supported way to start this item directly, so this opens{" "}
                    {PLATFORMS[s().platform].name} instead.
                  </p>
                </Show>

                <Show when={s().update || store.updateJobs().has(s().id)}>
                  <div
                    class="update-banner"
                    classList={{
                      active: s().update?.status === "downloading" || store.updateJobs().get(s().id)?.phase === "downloading",
                    }}
                  >
                    <UpdateStatus source={s()} title={props.game.title} />
                  </div>
                </Show>

                <Show when={!runnable(s()) && s().can_install}>
                  <p class="hint">Installation runs in {PLATFORMS[s().platform].name}; it appears here once finished.</p>
                </Show>

                <div class="plan-controls">
                  <label class="setting-row">
                    <span>Access on {PLATFORMS[s().platform].name}</span>
                    <select class="select" value={s().access ?? ""} onChange={(e) => store.edit(props.game.id,
                      { kind: "access", source: s().id, value: e.currentTarget.value || null })}>
                      <Show when={s().access === "library"}><option value="library">Restored from backup</option></Show>
                      <option value="">{s().owned ? "Owned · synced" : s().installed ? "Installed" : "Clear manual entry"}</option>
                      <option value="owned">Owned</option>
                      <option value="subscription">Subscription</option>
                    </select>
                  </label>
                  <label class="setting-row">
                    <span>Progress</span>
                    <select class="select" value={props.game.progress ?? ""} onChange={(e) => store.edit(props.game.id, { kind: "progress", value: e.currentTarget.value })}>
                      <option value="">Unmarked</option>
                      <option value="playing">Playing</option>
                      <option value="paused">On hold</option>
                      <option value="finished">Finished</option>
                      <option value="dropped">Dropped</option>
                    </select>
                  </label>
                  <label class="toggle">
                    <input
                      type="checkbox"
                      checked={props.game.local_coop}
                      onChange={(e) => store.edit(props.game.id, { kind: "coop", value: e.currentTarget.checked })}
                    />
                    Local co-op
                  </label>
                  <div class="action-row">
                    <button class="btn" onClick={() => store.edit(props.game.id, { kind: "queue", action: props.game.queue_position == null ? "add" : "remove" })}>
                      {props.game.queue_position == null ? "Add to Play Next" : "Remove from Play Next"}
                    </button>
                    <Show when={props.game.queue_position != null}>
                      <button class="icon-btn-flat" title="Move earlier" onClick={() => store.edit(props.game.id, { kind: "queue", action: "up" })}>
                        <Icon name="chevronUp" size={15} />
                      </button>
                      <button class="icon-btn-flat" title="Move later" onClick={() => store.edit(props.game.id, { kind: "queue", action: "down" })}>
                        <Icon name="chevronDown" size={15} />
                      </button>
                    </Show>
                  </div>
                </div>
                <div class="detail-metrics">
                  <div class="detail-metric">
                    <span class="detail-metric-label">Playtime</span>
                    <span class="detail-metric-value">{s().playtime_secs ? duration(s().playtime_secs) : "—"}</span>
                    <Show when={s().reported_secs != null && (s().playtime_secs ?? 0) > (s().reported_secs ?? 0)}>
                      <small>
                        {duration(s().reported_secs)} + {duration((s().playtime_secs ?? 0) - (s().reported_secs ?? 0))} tracked
                      </small>
                    </Show>
                  </div>
                  <div class="detail-metric">
                    <span class="detail-metric-label">Last played</span>
                    <span class="detail-metric-value">{relativeTime(s().last_played)}</span>
                    <Show when={s().sessions > 0}>
                      <small>
                        {s().sessions} session{s().sessions === 1 ? "" : "s"} tracked
                      </small>
                    </Show>
                  </div>
                </div>

                <Show when={s().install_dir}>
                  <div class="detail-path" title={s().install_dir!}>
                    <span class="detail-metric-label">Install location</span>
                    <span class="path">{s().install_dir}</span>
                  </div>
                </Show>

                <details class="launch-opts" open={store.collections().some((c) => props.game.collections.includes(c.id))}>
                  <summary>Collections</summary>
                  <Show
                    when={store.collections().length > 0}
                    fallback={<p class="hint">Create collections with the + button in Library tabs.</p>}
                  >
                    <div class="check-list">
                      <For each={store.collections()}>
                        {(c) => (
                          <label class="toggle">
                            <input
                              type="checkbox"
                              checked={props.game.collections.includes(c.id)}
                              onChange={(e) => toggleCollection(c.id, e.currentTarget.checked)}
                            />
                            {c.name}
                          </label>
                        )}
                      </For>
                    </div>
                  </Show>
                </details>

                <SavesSection game={props.game} />

                <Show when={store.settings()["discord:enabled"] === true}>
                  <label class="toggle">
                    <input
                      type="checkbox"
                      checked={props.game.presence_hidden}
                      onChange={(e) => store.act(() => api.setPresenceHidden(props.game.id, e.currentTarget.checked))}
                    />
                    Hide from Discord activity
                  </label>
                </Show>

                <details class="launch-opts">
                  <summary>Grouping</summary>
                  <p class="hint">
                    Copies of the same game across launchers are grouped automatically. Merge a missed duplicate below, or
                    split grouped entries above.
                  </p>
                  <Show
                    when={merging()}
                    fallback={
                      <button class="btn" onClick={() => setMerging(true)}>
                        Merge with another entry…
                      </button>
                    }
                  >
                    <MergePicker game={props.game} onDone={() => setMerging(false)} />
                  </Show>
                </details>

                <details class="launch-opts" open={!!s().exe_override || s().extra_args.length > 0 || s().launch_direct != null}>
                  <summary>Launch options</summary>
                  <Show when={s().can_direct && !s().exe_override}>
                    <label>
                      <span>Start with</span>
                      <select
                        class="select"
                        value={s().launch_direct == null ? "" : s().launch_direct ? "direct" : "store"}
                        onChange={(e) => {
                          const v = e.currentTarget.value;
                          void store.act(() => api.setLaunchVia(s().id, v ? v === "direct" : null));
                        }}
                      >
                        <option value="">
                          Default ({store.settings()["launch:direct"] === false ? PLATFORMS[s().platform].name : "directly"})
                        </option>
                        <option value="direct">Directly, without {PLATFORMS[s().platform].name}</option>
                        <option value="store">{PLATFORMS[s().platform].name}</option>
                      </select>
                    </label>
                    <p class="hint">
                      Started directly, {PLATFORMS[s().platform].name}'s cloud saves, achievements and overlay don't run.
                    </p>
                  </Show>
                  <label>
                    <span>Executable override</span>
                    <div class="input-row">
                      <input
                        value={exe()}
                        onInput={(e) => setExe(e.currentTarget.value)}
                        placeholder={`Use ${PLATFORMS[s().platform].name}'s launch (default)`}
                        spellcheck={false}
                      />
                      <button class="btn" onClick={browseExe}>
                        Browse
                      </button>
                    </div>
                  </label>
                  <label>
                    <span>Extra arguments</span>
                    <input
                      value={args()}
                      disabled={!argsEnabled()}
                      onInput={(e) => setArgs(e.currentTarget.value)}
                      placeholder={argsEnabled() ? "-novid -high" : "Not supported by this launch method"}
                      spellcheck={false}
                    />
                  </label>
                  <Show when={s().exe_override || exe()}>
                    <p class="hint">
                      Starts the executable directly, bypassing {PLATFORMS[s().platform].name}. Games requiring store DRM or
                      anti-cheat may refuse to launch.
                    </p>
                  </Show>
                  <div class="action-row">
                    <button
                      class="btn btn-primary"
                      disabled={!dirty()}
                      onClick={() =>
                        store.act(
                          () => api.setOverrides(s().id, argsEnabled() ? splitArgs(args()) : [], exe().trim() || null),
                          "Launch options saved",
                        )
                      }
                    >
                      Save
                    </button>
                    <button
                      class="btn"
                      disabled={!s().exe_override && s().extra_args.length === 0}
                      onClick={() => store.act(() => api.setOverrides(s().id, [], null), "Launch options reset")}
                    >
                      Reset
                    </button>
                  </div>
                </details>
              </>
            )}
          </Show>
        </div>
      </div>

      <Show when={source()}>
        {(s) => {
          const label = () => (launchLabel(s()) === "Play" ? "Launch" : launchLabel(s()));
          return (
            <footer class="detail-foot">
              <button
                class="play-btn"
                classList={{ install: !runnable(s()) && s().can_install }}
                disabled={!actionable(s())}
                onClick={() => void store.launch(s().id)}
              >
                <Show when={runnable(s())}>
                  <Icon name="play" size={15} solid />
                </Show>
                {label()}
              </button>
              <button
                class="square-btn"
                classList={{ fav: props.game.favorite }}
                title={props.game.favorite ? "Remove from favorites" : "Add to favorites"}
                onClick={() => store.act(() => api.setFavorite(props.game.id, !props.game.favorite))}
              >
                <Icon name="star" size={16} solid={props.game.favorite} />
              </button>
              <button
                class="square-btn"
                title="Open install folder"
                disabled={!s().install_dir}
                onClick={() => store.act(() => api.openFolder(s().id))}
              >
                <Icon name="folder" size={16} />
              </button>
            </footer>
          );
        }}
      </Show>
      <Show when={editingArt()}>
        <Portal>
          <ArtworkDialog game={props.game} onClose={() => setEditingArt(false)} />
        </Portal>
      </Show>
    </aside>
  );
}
