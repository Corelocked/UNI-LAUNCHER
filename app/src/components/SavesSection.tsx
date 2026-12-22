import { open } from "@tauri-apps/plugin-dialog";
import { ask } from "../dialogs";
import { For, Show, createResource, createSignal } from "solid-js";
import { api } from "../api";
import { bytes, relativeTime, when } from "../format";
import { store } from "../store";
import type { GameSaves, GameView, SnapshotReason, SnapshotView } from "../types";
import { Icon } from "./Icon";

const REASON: Record<SnapshotReason, string> = {
  manual: "Manual",
  auto: "After playing",
  pre_restore: "Before a restore",
};

const MATCH: Record<NonNullable<GameSaves["matched_by"]>, string> = {
  manual: "chosen by you",
  steam_id: "matched by Steam app ID",
  title: "matched by title",
  alias: "matched by alternative title",
};

/** Save locations, backup/restore and history for one game (detail panel). */
export function SavesSection(props: { game: GameView }) {
  const [opened, setOpened] = createSignal(false);
  const [showHistory, setShowHistory] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [picking, setPicking] = createSignal(false);

  const [info, { refetch }] = createResource(
    () => (opened() ? { id: props.game.id, v: store.savesVersion() } : false),
    ({ id }) => api.gameSaves(id),
  );
  const [history, { refetch: refetchHistory }] = createResource(
    () => (opened() && showHistory() ? { id: props.game.id, v: store.savesVersion() } : false),
    ({ id }) => api.snapshots(id),
  );

  async function run<T>(fn: () => Promise<T>): Promise<T | undefined> {
    setBusy(true);
    try {
      return await fn();
    } catch (e) {
      store.toast(String(e), "error");
    } finally {
      setBusy(false);
    }
  }

  async function backup() {
    const r = await run(() => api.backupSaves(props.game.id));
    if (!r) return;
    if (r.skipped) store.toast(`Nothing backed up: ${r.skipped}`);
    else if (r.errors.length) store.toast(`Backed up on this PC; ${r.errors.map((e) => `${e.name}: ${e.error}`).join("; ")}`, "error");
    else store.toast(r.uploaded ? `Saves backed up to this PC and ${r.uploaded} location(s)` : "Saves backed up on this PC");
    void refetch();
    if (showHistory()) void refetchHistory();
  }

  async function restore(s: SnapshotView) {
    const yes = await ask(
      `Restore the saves of "${props.game.title}" from ${when(s.created_at)} (${s.machine})? Files on this PC are overwritten; their current state is backed up to this PC's history first. Close the game before restoring.`,
      { title: "Restore saves", kind: "warning" },
    );
    if (!yes) return;
    const r = await run(() => api.restoreSnapshot(props.game.id, s.backend_id, s.id));
    if (!r) return;
    store.toast(
      r.skipped.length
        ? `Restored ${r.files} files; ${r.skipped.length} had no location on this PC (is the game installed?)`
        : `Restored ${r.files} files (${bytes(r.bytes)})`,
      r.skipped.length ? "error" : "info",
    );
    store.bumpSaves();
  }

  async function remove(s: SnapshotView) {
    const yes = await ask(`Delete the backup from ${when(s.created_at)} on ${s.backend_name}?`, {
      title: "Delete backup",
      kind: "warning",
    });
    if (!yes) return;
    await run(() => api.deleteSnapshot(props.game.id, s.backend_id, s.id));
    void refetchHistory();
  }

  async function savePrefs(patch: Partial<GameSaves["prefs"]>) {
    const cur = info();
    if (!cur) return;
    await run(() => api.setSavePrefs(props.game.id, { ...cur.prefs, ...patch }));
    void refetch();
  }

  async function addFolder() {
    const picked = await open({ directory: true, title: "Choose a folder with this game's saves" });
    if (typeof picked !== "string") return;
    const cur = info()?.prefs.custom_paths ?? [];
    if (!cur.includes(picked)) await savePrefs({ custom_paths: [...cur, picked] });
  }

  return (
    <details class="launch-opts" onToggle={(e) => setOpened(e.currentTarget.open)}>
      <summary>Save backups</summary>
      <Show when={info()} fallback={<p class="hint">{info.error ? String(info.error) : "Looking for save files…"}</p>}>
        {(i) => (
          <div class="saves">
            <p class="hint">
              <Show
                when={i().manifest_name}
                fallback={
                  i().manifest_ready
                    ? "This game's save location isn't in the PCGamingWiki data. Pick the matching entry or add its save folder yourself."
                    : "Save locations are still being downloaded (PCGamingWiki data via Ludusavi). You can add a folder yourself meanwhile."
                }
              >
                Save locations from PCGamingWiki (via Ludusavi): <strong>{i().manifest_name}</strong>,{" "}
                {MATCH[i().matched_by ?? "title"]}.
              </Show>
            </p>

            <Show when={i().locations.length > 0}>
              <ul class="save-locations">
                <For each={i().locations}>
                  {(l) => (
                    <li classList={{ empty: l.files === 0 }}>
                      <span class="path" title={l.template}>
                        {l.resolved}
                      </span>
                      <small class="muted">{l.files ? `${l.files} files · ${bytes(l.bytes)}` : "nothing here"}</small>
                      <Show when={l.custom}>
                        <button
                          class="icon-btn-flat"
                          title="Remove this folder"
                          onClick={() => savePrefs({ custom_paths: i().prefs.custom_paths.filter((p) => p !== l.template) })}
                        >
                          <Icon name="close" size={14} />
                        </button>
                      </Show>
                    </li>
                  )}
                </For>
              </ul>
            </Show>
            <Show when={!i().install_known && i().manifest_name}>
              <p class="hint">The install folder is unknown, so saves stored inside it can't be found.</p>
            </Show>
            <For each={i().warnings}>{(w) => <p class="hint">{w}</p>}</For>

            <div class="action-row">
              <button class="btn btn-primary" disabled={busy() || i().files === 0} onClick={backup}>
                {busy() ? "Working…" : "Back up now"}
              </button>
              <button class="btn" disabled={busy()} onClick={() => setShowHistory((v) => !v)}>
                {showHistory() ? "Hide backups" : "Backups…"}
              </button>
              <button class="btn" disabled={busy()} onClick={addFolder}>
                Add folder…
              </button>
              <button class="btn" disabled={busy()} onClick={() => setPicking((v) => !v)}>
                {i().manifest_name ? "Wrong game?" : "Find entry…"}
              </button>
            </div>

            <Show when={picking()}>
              <ManifestPicker
                current={i().prefs.manifest_name}
                onPick={async (name) => {
                  setPicking(false);
                  await savePrefs({ manifest_name: name });
                }}
              />
            </Show>

            <label class="toggle">
              <input type="checkbox" checked={i().prefs.auto_sync} onChange={(e) => savePrefs({ auto_sync: e.currentTarget.checked })} />
              Back up after playing and fetch newer saves before launching
            </label>
            <Show when={i().base}>
              {(b) => <p class="hint">Last in sync {relativeTime(b().synced_at)}.</p>}
            </Show>

            <Show when={showHistory()}>
              <Show when={history()} fallback={<p class="hint">Loading backups…</p>}>
                {(h) => (
                  <>
                    <For each={h().errors}>
                      {(e) => (
                        <p class="error-text">
                          {e.name}: {e.error}
                        </p>
                      )}
                    </For>
                    <Show when={h().items.length > 0} fallback={<p class="hint">No backups yet.</p>}>
                      <ul class="snapshot-list">
                        <For each={h().items}>
                          {(s) => (
                            <li>
                              <div class="snapshot-main">
                                <span>
                                  {when(s.created_at)}
                                  <Show when={s.tree_hash === h().local_tree}>
                                    <span class="tag" title="Identical to the files on this PC">
                                      current
                                    </span>
                                  </Show>
                                </span>
                                <small class="muted">
                                  {s.backend_name} · {s.machine} · {REASON[s.reason]} · {s.files} files · {bytes(s.size)}
                                </small>
                              </div>
                              <button
                                class="btn"
                                disabled={busy() || s.tree_hash === h().local_tree}
                                onClick={() => restore(s)}
                              >
                                Restore
                              </button>
                              <button class="icon-btn-flat" title="Delete this backup" disabled={busy()} onClick={() => remove(s)}>
                                <Icon name="trash" size={14} />
                              </button>
                            </li>
                          )}
                        </For>
                      </ul>
                    </Show>
                  </>
                )}
              </Show>
            </Show>
          </div>
        )}
      </Show>
    </details>
  );
}

function ManifestPicker(props: { current: string | null; onPick: (name: string | null) => void }) {
  const [q, setQ] = createSignal("");
  const [results] = createResource(
    () => q().trim(),
    (query) => (query.length >= 2 ? api.searchManifest(query) : Promise.resolve([])),
  );
  return (
    <div class="merge-picker">
      <input
        type="search"
        placeholder="Search PCGamingWiki titles…"
        value={q()}
        onInput={(e) => setQ(e.currentTarget.value)}
        ref={(el) => queueMicrotask(() => el.focus())}
        spellcheck={false}
      />
      <div class="merge-list">
        <Show when={props.current}>
          <button class="merge-item" onClick={() => props.onPick(null)}>
            <span class="merge-title">Use the automatic match</span>
          </button>
        </Show>
        <For each={results() ?? []} fallback={<p class="hint">{q().trim().length >= 2 ? "No matches." : "Type a title."}</p>}>
          {(name) => (
            <button class="merge-item" onClick={() => props.onPick(name)}>
              <span class="merge-title">{name}</span>
            </button>
          )}
        </For>
      </div>
    </div>
  );
}
