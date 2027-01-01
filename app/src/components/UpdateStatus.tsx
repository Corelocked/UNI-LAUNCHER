import { Match, Show, Switch, createSignal } from "solid-js";
import { api } from "../api";
import { ask } from "../dialogs";
import { bytes, canOpenUpdate, updateLabel } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import type { SourceView, UpdateJob } from "../types";

const percent = (done: number, total: number) => (total > 0 ? Math.min(100, (done / total) * 100) : 0);

function jobLabel(j: UpdateJob): string {
  const to = j.version ? ` to ${j.version}` : "";
  const amount = `${Math.floor(percent(j.downloaded, j.total))}% of ${bytes(j.total)}`;
  switch (j.phase) {
    case "preparing":
      return "Preparing update…";
    case "downloading":
      return `Updating${to} · ${amount}`;
    case "waiting_for_game":
      return "Close the game to finish updating";
    case "installing":
      return "Installing update…";
    case "paused":
      return `Update paused · ${amount}`;
    case "failed":
      return "Update stopped";
  }
}

function jobDetail(j: UpdateJob): string {
  switch (j.phase) {
    case "downloading": {
      if (!j.speed) return "Downloading…";
      const mins = Math.ceil((j.total - j.downloaded) / j.speed / 60);
      const left = mins >= 60 ? `${Math.floor(mins / 60)} h ${mins % 60} min` : `${mins} min`;
      return `${bytes(j.speed)}/s · about ${left} left`;
    }
    case "failed":
      return j.error ?? "Something went wrong.";
    case "paused":
      return "The downloaded part is kept.";
    default:
      return "";
  }
}

/** One copy's update: its progress, and the buttons that control it. */
export function UpdateStatus(props: { source: SourceView; title: string }) {
  const [busy, setBusy] = createSignal(false);
  const job = () => store.updateJobs().get(props.source.id);
  const launcher = () => PLATFORMS[props.source.platform].name;

  async function run(fn: () => Promise<unknown>) {
    if (busy()) return;
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      store.toast(String(e), "error");
    } finally {
      setBusy(false);
    }
  }

  async function begin() {
    const plan = await api.updatePlan(props.source.id);
    const yes = await ask(
      plan.finish_only
        ? `The update of ${props.title} to ${plan.to} was interrupted while installing. Finish it now?`
        : `Update ${props.title} from ${plan.from} to ${plan.to}?\n\n` +
            `Download: ${bytes(plan.download_bytes)}\nFree space needed meanwhile: ${bytes(plan.disk_bytes)}\n\n` +
            `Uni Launcher downloads the files from the game's official servers and checks each one. ` +
            `This is not an official ${launcher()} feature; you can still update in ${launcher()} instead.`,
      { title: "Update game", kind: "info", okLabel: plan.finish_only ? "Finish" : "Update", cancelLabel: "Cancel" },
    );
    if (yes) await api.updateStart(props.source.id);
  }

  async function discard() {
    const yes = await ask(`Delete what was downloaded for the ${props.title} update? The installed game is not touched.`, {
      title: "Cancel update",
      kind: "warning",
      okLabel: "Delete",
      cancelLabel: "Keep",
    });
    if (yes) await api.updateDiscard(props.source.id);
  }

  const track = (pct: number) => (
    <span class="update-track" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.floor(pct)}>
      <span class="update-fill" style={{ width: `${pct}%` }} />
    </span>
  );

  return (
    <Switch>
      <Match when={job()}>
        {(j) => (
          <>
            <div class="update-text">
              <strong>{jobLabel(j())}</strong>
              <Show when={j().total > 0 && j().phase !== "preparing"}>{track(percent(j().downloaded, j().total))}</Show>
              <Show when={jobDetail(j())}>
                <span class="muted">{jobDetail(j())}</span>
              </Show>
            </div>
            <Show when={j().phase === "downloading" || j().phase === "waiting_for_game"}>
              <button class="btn" disabled={busy()} onClick={() => run(() => api.updatePause(props.source.id))}>
                Pause
              </button>
            </Show>
            <Show when={j().phase === "paused" || j().phase === "failed"}>
              <button class="btn" disabled={busy()} onClick={() => run(discard)}>
                Cancel
              </button>
              <button class="btn btn-primary" disabled={busy()} onClick={() => run(() => api.updateStart(props.source.id))}>
                {j().phase === "paused" ? "Resume" : "Try again"}
              </button>
            </Show>
          </>
        )}
      </Match>
      <Match when={props.source.update}>
        {(u) => (
          <>
            <div class="update-text">
              <strong>{updateLabel(u())}</strong>
              <Show when={u().total && u().downloaded != null}>{track(percent(u().downloaded!, u().total!))}</Show>
              <span class="muted">
                {u().status === "downloading"
                  ? `Downloading in ${launcher()}…`
                  : u().in_app
                    ? "Downloads and installs right here."
                    : props.source.platform === "steam"
                      ? "Steam has to start this one; progress shows here."
                      : `Open ${launcher()} to start this update.`}
              </span>
            </div>
            <Show when={u().in_app}>
              <button class="btn btn-primary" disabled={busy()} onClick={() => run(begin)}>
                {busy() ? "Checking…" : "Update"}
              </button>
            </Show>
            <Show when={canOpenUpdate(props.source)}>
              <button
                class="btn"
                title={`Open ${launcher()}`}
                onClick={() => store.act(() => api.update(props.source.id))}
              >
                {u().in_app ? `Open ${launcher()}` : u().status === "downloading" ? "View" : "Update"}
              </button>
            </Show>
          </>
        )}
      </Match>
    </Switch>
  );
}
