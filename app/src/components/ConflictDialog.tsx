import { Show, createSignal, onCleanup, onMount } from "solid-js";
import { bytes, relativeTime, when } from "../format";
import { store } from "../store";
import type { SaveChoice, SaveConflict } from "../types";
import { Icon } from "./Icon";

/** Both this PC and a backup changed since the last sync: the user picks which save to keep. */
export function ConflictDialog(props: { conflict: SaveConflict }) {
  const [busy, setBusy] = createSignal(false);
  const cancel = () => store.setConflict(null);

  onMount(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !busy() && cancel();
    window.addEventListener("keydown", onKey);
    onCleanup(() => window.removeEventListener("keydown", onKey));
  });

  async function choose(choice: SaveChoice) {
    setBusy(true);
    try {
      await store.launch(props.conflict.source_id, choice);
    } finally {
      setBusy(false);
    }
  }

  const c = () => props.conflict;
  const cloudNewer = () => (c().local_modified ?? 0) < c().cloud.created_at;

  return (
    <div class="modal-backdrop" onClick={(e) => e.target === e.currentTarget && !busy() && cancel()}>
      <div class="modal conflict" role="alertdialog" aria-labelledby="conflict-title">
        <div class="modal-head">
          <h3 id="conflict-title">Which save do you want to play with?</h3>
          <button type="button" class="icon-btn-flat" title="Close (Esc)" disabled={busy()} onClick={cancel}>
            <Icon name="close" size={16} />
          </button>
        </div>
        <p class="hint">
          The saves of <strong>{c().title}</strong> changed on this PC and in a backup since they were last in sync. Whichever
          you don't pick is kept in the backup history, so nothing is lost.
        </p>
        <div class="conflict-options">
          <button class="conflict-option" disabled={busy()} onClick={() => choose("local")}>
            <span class="conflict-heading">
              This PC
              <Show when={!cloudNewer()}>
                <span class="tag">newer</span>
              </Show>
            </span>
            <span>
              Changed {c().local_modified ? relativeTime(c().local_modified) : "—"}
              <Show when={c().local_modified}>
                <small class="muted"> ({when(c().local_modified!)})</small>
              </Show>
            </span>
            <small class="muted">
              {c().local_files} files · {bytes(c().local_size)} · uploaded as the newest backup
            </small>
          </button>
          <button class="conflict-option" disabled={busy()} onClick={() => choose("cloud")}>
            <span class="conflict-heading">
              Backup on {c().cloud.backend_name}
              <Show when={cloudNewer()}>
                <span class="tag">newer</span>
              </Show>
            </span>
            <span>
              Saved {relativeTime(c().cloud.created_at)} on {c().cloud.machine}
              <small class="muted"> ({when(c().cloud.created_at)})</small>
            </span>
            <small class="muted">
              {c().cloud.files} files · {bytes(c().cloud.size)} · this PC's current files are backed up first
            </small>
          </button>
        </div>
        <div class="action-row end">
          <button class="btn" disabled={busy()} onClick={cancel}>
            Cancel
          </button>
        </div>
      </div>
    </div>
  );
}
