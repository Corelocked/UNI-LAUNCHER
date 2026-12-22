import { ask, open } from "@tauri-apps/plugin-dialog";
import { For, Show, createEffect, createMemo, createSignal, on } from "solid-js";
import { Portal } from "solid-js/web";
import { api, joinArgs, splitArgs } from "../api";
import { useClock } from "../clock";
import { duration, elapsed, placeholderArt, relativeTime, updateLabel } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { GameView, SourceView } from "../types";
import { TileArt, gameLine } from "./GameCard";
import { ArtworkDialog } from "./ArtworkDialog";
import { Icon } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";
import { SavesSection } from "./SavesSection";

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
  const [sourceId, setSourceId] = createSignal<number | null>(null);
  const [merging, setMerging] = createSignal(false);
  const [editingArt, setEditingArt] = createSignal(false);
  // Default to the first (installed-first) source whenever another game is selected.
  createEffect(
    on(
      () => props.game.id,
      () => {
        setSourceId(props.game.sources[0]?.id ?? null);
        setMerging(false);
        setEditingArt(false);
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
        <button class="bar-btn detail-art-edit" title="Edit artwork" onClick={() => setEditingArt(true)}>
          <Icon name="edit" size={15} />
        </button>
        <button class="bar-btn detail-close" title="Close (Esc)" onClick={() => store.setSelectedId(null)}>
          <Icon name="close" size={16} />
        </button>
      </div>

      <div class="detail-body">
        <div class="detail-heading">
          <h2 class="detail-title">{props.game.title}</h2>
          <p class="detail-sub">{gameLine(props.game)}</p>
        </div>

        <Show when={props.game.sources.length > 1}>
          <div class="section-label">Available on</div>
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
                        {s.installed ? (s.subtitle ?? "Installed") : s.owned ? "Owned · not installed" : "Not installed"}
                      </small>
                    </span>
                  </button>
                  <button class="icon-btn-flat" title="Split into a separate entry" onClick={() => split(s)}>
                    ⇥
                  </button>
                </div>
              )}
            </For>
          </div>
        </Show>

        <Show when={source()}>
          {(s) => (
            <>
              <Show when={store.playing().get(props.game.id)}>
                {(l) => (
                  <div class="now-playing-chip">
                    <span class="live-dot" aria-hidden="true" />
                    Playing now · {elapsed(l().started_at, now())}
                  </div>
                )}
              </Show>
              <Show when={runnable(s()) && caps()?.launch_granularity === "client_only" && !s().exe_override}>
                <p class="hint">
                  {PLATFORMS[s().platform].name} has no supported way to start this item from another app, so this opens{" "}
                  {PLATFORMS[s().platform].name} and you pick it there.
                </p>
              </Show>
              <Show when={s().update}>
                {(u) => (
                  <div class="update-banner" classList={{ active: u().status === "downloading" }}>
                    <div class="update-text">
                      <strong>{updateLabel(u())}</strong>
                      <Show when={u().status === "downloading" && u().total && u().downloaded != null}>
                        <span class="update-track">
                          <span class="update-fill" style={{ width: `${(u().downloaded! / u().total!) * 100}%` }} />
                        </span>
                      </Show>
                      <span class="muted">
                        {u().status === "downloading"
                          ? "Steam is downloading it; progress updates here on its own."
                          : "Steam runs updates. Open its Downloads page to start or resume it."}
                      </span>
                    </div>
                    <Show when={s().platform === "steam"}>
                      <button class="btn" onClick={() => store.act(() => api.update(s().id))}>
                        {u().status === "downloading" ? "View in Steam" : "Update"}
                      </button>
                    </Show>
                  </div>
                )}
              </Show>
              <Show when={!runnable(s()) && s().can_install}>
                <p class="hint">Installation runs in {PLATFORMS[s().platform].name}; it shows up here when it finishes.</p>
              </Show>

              <div class="action-row">
                <button class="btn" onClick={() => setEditingArt(true)}>
                  Edit artwork
                </button>
                <button class="btn" onClick={() => store.act(() => api.setHidden(props.game.id, !props.game.hidden))}>
                  {props.game.hidden ? "Unhide" : "Hide"}
                </button>
                <Show when={s().can_uninstall && s().installed}>
                  <button class="btn btn-danger" onClick={() => uninstall(s())}>
                    Uninstall
                  </button>
                </Show>
                <Show when={isManualOnly()}>
                  <button class="btn btn-danger" onClick={removeManual}>
                    Remove
                  </button>
                </Show>
              </div>

              <dl class="facts facts-rows">
                <dt>Source</dt>
                <dd>
                  {PLATFORMS[s().platform].name}
                  <Show when={s().subtitle}> · {s().subtitle}</Show>
                </dd>
                <dt>Last played</dt>
                <dd>{relativeTime(s().last_played)}</dd>
                <Show when={s().playtime_secs}>
                  <dt>Playtime</dt>
                  <dd>
                    {duration(s().playtime_secs)}
                    <Show when={s().reported_secs != null && (s().playtime_secs ?? 0) > (s().reported_secs ?? 0)}>
                      <small class="muted playtime-split">
                        {duration(s().reported_secs)} from {PLATFORMS[s().platform].name} +{" "}
                        {duration((s().playtime_secs ?? 0) - (s().reported_secs ?? 0))} tracked since
                      </small>
                    </Show>
                    <Show when={s().reported_secs != null && s().playtime_secs === s().reported_secs}>
                      <small class="muted"> (reported by {PLATFORMS[s().platform].name})</small>
                    </Show>
                  </dd>
                </Show>
                <Show when={s().sessions > 0}>
                  <dt>Sessions</dt>
                  <dd>
                    {s().sessions} tracked · {duration(s().tracked_secs)}
                  </dd>
                </Show>
                <Show when={s().install_dir}>
                  <dt>Location</dt>
                  <dd class="path">{s().install_dir}</dd>
                </Show>
              </dl>

              <details class="launch-opts" open={store.collections().some((c) => props.game.collections.includes(c.id))}>
                <summary>Collections</summary>
                <Show
                  when={store.collections().length > 0}
                  fallback={<p class="hint">Create collections with the + in the Library tabs.</p>}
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
                  Never show this game in Discord
                </label>
              </Show>

              <details class="launch-opts">
                <summary>Grouping</summary>
                <p class="hint">
                  Copies of the same game on different platforms are grouped automatically. If a duplicate was missed,
                  merge it here; if two different games were grouped, split them above.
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

              <details class="launch-opts" open={!!s().exe_override || s().extra_args.length > 0}>
                <summary>Launch options</summary>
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
                    An executable override starts the game directly, bypassing {PLATFORMS[s().platform].name}. Games that
                    need their store's DRM or anti-cheat may refuse to start this way.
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
        {(s) => (
          <footer class="detail-foot">
            <button
              class="btn btn-primary btn-lg play-btn"
              classList={{ install: !runnable(s()) && s().can_install }}
              disabled={!actionable(s())}
              onClick={() => void store.launch(s().id)}
            >
              {launchLabel(s()) === "Play" ? "Launch" : launchLabel(s())}
            </button>
            <button
              class="square-btn"
              classList={{ fav: props.game.favorite }}
              title={props.game.favorite ? "Remove from favorites" : "Add to favorites"}
              onClick={() => store.act(() => api.setFavorite(props.game.id, !props.game.favorite))}
            >
              <Icon name="star" solid={props.game.favorite} />
            </button>
            <button
              class="square-btn"
              title="Open install folder"
              disabled={!s().install_dir}
              onClick={() => store.act(() => api.openFolder(s().id))}
            >
              <Icon name="folder" />
            </button>
          </footer>
        )}
      </Show>
      <Show when={editingArt()}>
        <Portal>
          <ArtworkDialog game={props.game} onClose={() => setEditingArt(false)} />
        </Portal>
      </Show>
    </aside>
  );
}
