import { open } from "@tauri-apps/plugin-dialog";
import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { api, splitArgs } from "../api";
import { PLATFORMS, PLATFORM_ORDER } from "../platforms";
import type { PlatformId } from "../types";
import { store } from "../store";
import { Icon } from "./Icon";

export function AddGameDialog(props: { onClose: () => void }) {
  const [catalog, setCatalog] = createSignal(false);
  const [platform, setPlatform] = createSignal<PlatformId>("gog");
  const [subscription, setSubscription] = createSignal(false);
  const [titles, setTitles] = createSignal("");
  const [title, setTitle] = createSignal("");
  const [exe, setExe] = createSignal("");
  const [args, setArgs] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  let titleInput!: HTMLInputElement;

  onMount(() => {
    titleInput.focus();
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && props.onClose();
    window.addEventListener("keydown", onKey);
    onCleanup(() => window.removeEventListener("keydown", onKey));
  });

  async function browse() {
    const picked = await open({ multiple: false, filters: [{ name: "Programs", extensions: ["exe", "bat", "cmd", "lnk"] }] });
    if (typeof picked !== "string") return;
    setExe(picked);
    if (!title().trim()) {
      const file = picked.split(/[\\/]/).pop() ?? "";
      setTitle(file.replace(/\.(exe|bat|cmd|lnk)$/i, ""));
    }
  }

  async function submit(e: Event) {
    e.preventDefault();
    setBusy(true);
    try {
      if (catalog()) {
        const count = await api.importTitles(platform(), titles(), subscription());
        store.setInstalledOnly(false);
        store.setRule("any");
        store.setView("all");
        store.setSelectedId(null);
        store.setPlatformFilter(platform());
        store.search("");
        await store.refresh();
        store.toast("Imported " + count + " titles");
        props.onClose();
        return;
      }
      const id = await api.addManual(title(), exe(), splitArgs(args()));
      await store.refresh();
      store.setSelectedId(id);
      store.toast(`Added ${title().trim()}`);
      props.onClose();
    } catch (err) {
      store.toast(String(err), "error");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div class="modal-backdrop" onClick={(e) => e.target === e.currentTarget && props.onClose()}>
      <form class="modal" onSubmit={submit}>
        <div class="modal-head">
          <h3>Add a game</h3>
          <button type="button" class="icon-btn-flat" title="Close (Esc)" onClick={props.onClose}>
            <Icon name="close" size={16} />
          </button>
        </div>
        <div class="segmented">
          <button type="button" classList={{ active: !catalog() }} onClick={() => setCatalog(false)}>Executable</button>
          <button type="button" classList={{ active: catalog() }} onClick={() => setCatalog(true)}>Import titles</button>
        </div>
        <Show when={catalog()}>
          <label>
            <span>Store</span>
            <select class="select" value={platform()} onChange={(e) => setPlatform(e.currentTarget.value as PlatformId)}>
              <For each={PLATFORM_ORDER.filter((p) => p !== "manual")}>{(p) => <option value={p}>{PLATFORMS[p].name}</option>}</For>
            </select>
          </label>
          <label>
            <span>Access</span>
            <select class="select" value={subscription() ? "subscription" : "owned"} onChange={(e) => setSubscription(e.currentTarget.value === "subscription")}>
              <option value="owned">Owned</option>
              <option value="subscription">Subscription</option>
            </select>
          </label>
          <label>
            <span>One title per line</span>
            <textarea rows={6} value={titles()} required onInput={(e) => setTitles(e.currentTarget.value)} />
          </label>
          <p class="hint">Matching titles are grouped. You can link an executable in launch options.</p>
        </Show>
        <Show when={!catalog()}>
        <p class="muted">For games and programs outside any store. The executable is launched directly.</p>
        <label>
          <span>Executable</span>
          <div class="input-row">
            <input value={exe()} onInput={(e) => setExe(e.currentTarget.value)} required spellcheck={false} />
            <button type="button" class="btn" onClick={browse}>
              Browse
            </button>
          </div>
        </label>
        <label>
          <span>Title</span>
          <input ref={titleInput} value={title()} onInput={(e) => setTitle(e.currentTarget.value)} required />
        </label>
        <label>
          <span>Arguments (optional)</span>
          <input value={args()} onInput={(e) => setArgs(e.currentTarget.value)} spellcheck={false} />
        </label>
        </Show>
        <div class="action-row end">
          <button type="button" class="btn" onClick={props.onClose}>
            Cancel
          </button>
          <button type="submit" class="btn btn-primary" disabled={busy() || (catalog() ? !titles().trim() : !title().trim() || !exe().trim())}>
            {catalog() ? "Import" : "Add game"}
          </button>
        </div>
      </form>
    </div>
  );
}
