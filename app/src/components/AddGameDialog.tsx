import { open } from "@tauri-apps/plugin-dialog";
import { createSignal, onMount } from "solid-js";
import { api, splitArgs } from "../api";
import { store } from "../store";

export function AddGameDialog(props: { onClose: () => void }) {
  const [title, setTitle] = createSignal("");
  const [exe, setExe] = createSignal("");
  const [args, setArgs] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  let titleInput!: HTMLInputElement;

  onMount(() => titleInput.focus());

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
      <form class="modal" onSubmit={submit} onKeyDown={(e) => e.key === "Escape" && props.onClose()}>
        <h3>Add a game</h3>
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
        <div class="action-row end">
          <button type="button" class="btn" onClick={props.onClose}>
            Cancel
          </button>
          <button type="submit" class="btn btn-primary" disabled={busy() || !title().trim() || !exe().trim()}>
            Add game
          </button>
        </div>
      </form>
    </div>
  );
}
