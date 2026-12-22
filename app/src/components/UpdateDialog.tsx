import { Show } from "solid-js";
import { updates } from "../updates";

/** "Uni Launcher x.y.z is available" with release notes and one-click install. */
export function UpdateDialog() {
  const close = () => updates.progress() === null && updates.setDialogOpen(false);
  return (
    <Show when={updates.dialogOpen() && updates.available()}>
      {(u) => (
        <div class="modal-backdrop" onClick={(e) => e.target === e.currentTarget && close()}>
          <div class="modal update-dialog" role="dialog" aria-label="Update available" onKeyDown={(e) => e.key === "Escape" && close()}>
            <h3>Uni Launcher {u().version} is available</h3>
            <p class="muted">
              You have {updates.version() || u().currentVersion}.
              <Show when={u().date}> Released {new Date(u().date!.replace(" ", "T")).toLocaleDateString()}.</Show>
            </p>
            <Show when={u().body}>
              <div class="update-notes">{u().body}</div>
            </Show>
            <Show
              when={updates.progress() !== null}
              fallback={
                <div class="action-row end">
                  <button class="btn" onClick={close}>
                    Later
                  </button>
                  <button class="btn btn-primary" onClick={() => updates.install()}>
                    Update and restart
                  </button>
                </div>
              }
            >
              <div class="update-progress">
                <span class="update-track">
                  <span class="update-fill" style={{ width: `${Math.round((updates.progress() ?? 0) * 100)}%` }} />
                </span>
                <span class="muted">
                  {(updates.progress() ?? 0) >= 1 ? "Installing… the launcher will restart" : `Downloading… ${Math.round((updates.progress() ?? 0) * 100)}%`}
                </span>
              </div>
            </Show>
          </div>
        </div>
      )}
    </Show>
  );
}
