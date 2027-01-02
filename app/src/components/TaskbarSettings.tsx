import { Show, createSignal, onMount } from "solid-js";
import { api } from "../api";
import { ask } from "../dialogs";
import { store } from "../store";
import type { TaskbarAction, TaskbarState } from "../types";

const [state, setState] = createSignal<TaskbarState>();
const [busy, setBusy] = createSignal(false);

async function act(action: TaskbarAction): Promise<boolean> {
  setBusy(true);
  try {
    setState(await api.taskbarDo(action));
    return true;
  } catch (e) {
    store.toast(String(e), "error");
    // Part of it may have worked.
    setState(await api.taskbar().catch(() => state()));
    return false;
  } finally {
    setBusy(false);
  }
}

/** Once, for those who had the launcher before the taskbar came with it. */
export async function offerTaskbar() {
  const now = await api.taskbar();
  if (!now?.bundled || now.installed || now.offered) return;
  await api.taskbarDo("offered");
  const yes = await ask(
    "Uni Launcher now comes with its own taskbar. It takes the place of the Windows taskbar and Start menu, and brings Spotify, Discord calls, downloads, device batteries and more.\n\nYou can switch it off at any time in Settings > Taskbar.",
    { title: "Set up the taskbar?", okLabel: "Set it up", cancelLabel: "Not now" },
  );
  if (yes && await act("install")) store.toast("Your new taskbar is ready");
}

/** `0.7.2-9` comes before `0.7.2-15`. */
const older = (a: string, b: string) => {
  const [x, y] = [a, b].map((v) => v.split(/[.-]/).map(Number));
  const i = [0, 1, 2, 3].find((i) => (x[i] ?? 0) !== (y[i] ?? 0));
  return i !== undefined && (x[i] ?? 0) < (y[i] ?? 0);
};

export function TaskbarTab() {
  onMount(() => void api.taskbar().then(setState).catch((e) => store.toast(String(e), "error")));
  const canUpdate = () => {
    const s = state();
    return !!s?.installed && !!s.bundled && older(s.installed, s.bundled);
  };
  return (
    <div class="settings-stack">
      <section class="settings-card">
        <h4>Uni Launcher taskbar</h4>
        <Show when={state()} fallback={<p class="hint">Checking…</p>}>
          {(s) => (
            <>
              <label class="toggle">
                <input type="checkbox" checked={s().running} disabled={busy() || (!s().installed && !s().bundled)}
                  onChange={async (e) => {
                    const input = e.currentTarget;
                    await act(!input.checked ? "stop" : s().installed ? "start" : "install");
                    input.checked = state()?.running ?? false;
                  }} />
                Use the Uni Launcher taskbar
              </label>
              <p class="hint" role="status">
                {busy() ? "One moment…"
                  : !s().installed && !s().bundled ? "The taskbar needs Windows 11."
                  : s().running ? "It takes the place of the Windows taskbar and Start menu. Switch it off to use only the launcher; your settings are kept."
                  : "Off. You have the Windows taskbar and only use the launcher, also after a restart."}
              </p>
              <Show when={s().installed}>
                <Show when={s().running}>
                  <label class="toggle">
                    <input type="checkbox" checked={s().startup} disabled={busy()}
                      onChange={async (e) => {
                        const input = e.currentTarget;
                        await act(input.checked ? "startup_on" : "startup_off");
                        input.checked = state()?.startup ?? false;
                      }} />
                    Start it with Windows
                  </label>
                </Show>
                <div class="action-row">
                  <button class="btn btn-primary" disabled={busy() || !s().running} onClick={() => act("settings")}>
                    Open taskbar settings
                  </button>
                  <Show when={s().running && canUpdate()}>
                    <button class="btn" disabled={busy()} onClick={() => act("install")}>Update to {s().bundled}</button>
                  </Show>
                  <button class="btn" disabled={busy()} onClick={() => act("remove")}>Remove…</button>
                </div>
                <p class="hint">Version {s().installed}. It also looks for new versions by itself.</p>
              </Show>
            </>
          )}
        </Show>
      </section>
      <section class="settings-card">
        <h4>What comes with it</h4>
        <p class="hint"><strong>In the bar:</strong> your apps, a pill for music and messages, Spotify, who is in your Discord call, AI limits, GitHub activity and the batteries of your devices.</p>
        <p class="hint"><strong>While you do other things:</strong> downloads and torrents that go on with the browser closed, and floating videos.</p>
        <p class="hint"><strong>In its settings:</strong> display, sound, network, storage, security, updates for your apps, wallpapers, and borderless or scaled games.</p>
        <p class="hint">
          The taskbar is Smooth, a program of its own under GPL-3.0.{" "}
          <a href="#" onClick={(e) => { e.preventDefault(); void api.openExternal("https://github.com/Corelocked/smooth"); }}>Source code</a>
        </p>
      </section>
    </div>
  );
}
