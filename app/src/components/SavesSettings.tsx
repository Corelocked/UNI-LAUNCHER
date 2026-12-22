import { open } from "@tauri-apps/plugin-dialog";
import { ask } from "../dialogs";
import { For, Match, Show, Switch, createResource, createSignal, onCleanup, onMount } from "solid-js";
import { api, events } from "../api";
import { relativeTime } from "../format";
import { store } from "../store";
import type { BackendConfig, BackendView, SyncFolder } from "../types";

type Kind = BackendConfig["kind"];

const KIND_LABEL: Record<Kind, string> = { local: "Folder", webdav: "WebDAV", s3: "S3" };

/** Settings → Cloud saves. */
export function SavesTab() {
  const [overview, { refetch, mutate }] = createResource(() => api.savesOverview());
  const [adding, setAdding] = createSignal(false);
  const get = <T,>(k: string, d: T): T => (store.settings()[k] as T | undefined) ?? d;
  const set = (k: string, v: unknown) => store.setSetting(k, v).catch((e) => store.toast(String(e), "error"));

  onMount(() => {
    const un = events.manifest(() => void refetch());
    onCleanup(() => void un.then((f) => f()));
  });

  async function test(b: BackendView) {
    try {
      await api.testBackend(b.id);
      store.toast(`${b.name}: connected`);
    } catch (e) {
      store.toast(`${b.name}: ${e}`, "error");
    }
    void refetch();
  }

  async function remove(b: BackendView) {
    const yes = await ask(
      `Stop backing up to ${b.name}? Its stored password and key are deleted from the system keychain. Backups already there are not deleted.`,
      { title: "Remove backup location", kind: "warning" },
    );
    if (!yes) return;
    await api.removeBackend(b.id).catch((e) => store.toast(String(e), "error"));
    void refetch();
  }

  async function toggle(b: BackendView, enabled: boolean) {
    await api.setBackendEnabled(b.id, enabled).catch((e) => store.toast(String(e), "error"));
    void refetch();
  }

  return (
    <div class="settings-stack">
      <section class="settings-card">
        <header>
          <div>
            <h4>Save backups</h4>
            <small class="muted">Back up automatically after playing and sync before launching</small>
          </div>
          <label class="toggle header-toggle">
            <input type="checkbox" checked={get("saves:auto", true)} onChange={(e) => set("saves:auto", e.currentTarget.checked)} />
            Enabled
          </label>
        </header>
        <p class="hint">
          Game saves are copied into compressed, checksummed snapshots: always on this PC (for rolling back), and to the
          locations below to move them between PCs. Before a game starts, a newer save from another PC is fetched; if
          both changed, you choose.
        </p>
        <label class="setting-row">
          <span>Backups kept per game in each location</span>
          <select class="select" value={String(get("saves:keep", 10))} onChange={(e) => set("saves:keep", Number(e.currentTarget.value))}>
            <For each={[3, 5, 10, 20, 50]}>{(n) => <option value={String(n)}>{n}</option>}</For>
          </select>
        </label>
        <div class="action-row">
          <button class="btn" onClick={() => api.openSaveHistory().catch((e) => store.toast(String(e), "error"))}>
            Open this PC's backup folder
          </button>
        </div>
      </section>

      <section class="settings-card">
        <header>
          <h4>Backup locations</h4>
          <Show when={!adding()}>
            <button class="btn btn-primary" onClick={() => setAdding(true)}>
              Add location
            </button>
          </Show>
        </header>
        <Show when={adding()}>
          <AddBackend
            syncFolders={overview()?.sync_folders ?? []}
            onDone={(added) => {
              setAdding(false);
              if (added) {
                mutate((o) => (o ? { ...o, backends: [...o.backends, added] } : o));
                store.toast(`${added.name} added`);
              }
            }}
          />
        </Show>
        <For each={overview()?.backends ?? []} fallback={<Show when={!adding()}><p class="hint">Only this PC so far.</p></Show>}>
          {(b) => (
            <div class="account-row backend-row">
              <div class="account-info">
                <strong>
                  {b.name}
                  <span class="tag">{KIND_LABEL[b.kind]}</span>
                  <Show when={b.encrypted}>
                    <span class="tag" title="End-to-end encrypted with your passphrase">
                      encrypted
                    </span>
                  </Show>
                </strong>
                <small class="muted path">{b.location}</small>
                <Show
                  when={b.last_error}
                  fallback={<small class="muted">{b.last_ok ? `Last OK ${relativeTime(b.last_ok)}` : ""}</small>}
                >
                  <small class="error-text">{b.last_error}</small>
                </Show>
              </div>
              <label class="toggle">
                <input type="checkbox" checked={b.enabled} onChange={(e) => toggle(b, e.currentTarget.checked)} />
                On
              </label>
              <button class="btn" onClick={() => test(b)}>
                Test
              </button>
              <button class="btn btn-danger" onClick={() => remove(b)}>
                Remove
              </button>
            </div>
          )}
        </For>
        <p class="hint">
          Google Drive, OneDrive, Dropbox and iCloud: choose <strong>Folder</strong> and pick the folder their desktop app
          keeps in sync; that app does the uploading, and this launcher never sees your account.
        </p>
      </section>

      <section class="settings-card">
        <h4>Save locations database</h4>
        <Show when={overview()}>
          {(o) => (
            <p class="hint">
              <Show when={o().manifest.games > 0} fallback="Not downloaded yet.">
                Knows where {o().manifest.games.toLocaleString()} games keep their saves. Checked{" "}
                {relativeTime(o().manifest.checked_at)}.
              </Show>{" "}
              Data from PCGamingWiki, compiled by the Ludusavi project. Games that store saves only in the Windows registry
              are not covered yet.
            </p>
          )}
        </Show>
        <div class="action-row">
          <button
            class="btn"
            disabled={overview()?.manifest_refreshing}
            onClick={async () => {
              mutate((o) => (o ? { ...o, manifest_refreshing: true } : o));
              await api.refreshManifest().catch((e) => store.toast(String(e), "error"));
              void refetch();
            }}
          >
            {overview()?.manifest_refreshing ? "Updating…" : "Check for updates"}
          </button>
        </div>
      </section>
    </div>
  );
}

function AddBackend(props: { syncFolders: SyncFolder[]; onDone: (added: BackendView | null) => void }) {
  const [kind, setKind] = createSignal<Kind>("local");
  const [name, setName] = createSignal("");
  const [path, setPath] = createSignal("");
  const [url, setUrl] = createSignal("");
  const [user, setUser] = createSignal("");
  const [endpoint, setEndpoint] = createSignal("");
  const [region, setRegion] = createSignal("us-east-1");
  const [bucket, setBucket] = createSignal("");
  const [prefix, setPrefix] = createSignal("");
  const [keyId, setKeyId] = createSignal("");
  const [pathStyle, setPathStyle] = createSignal(false);
  const [secret, setSecret] = createSignal("");
  const [encrypt, setEncrypt] = createSignal(false);
  const [pass, setPass] = createSignal("");
  const [pass2, setPass2] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);

  function usePreset(f: SyncFolder) {
    setKind("local");
    setPath(`${f.path}${f.path.endsWith("\\") || f.path.endsWith("/") ? "" : "\\"}Game Saves`);
    if (!name().trim()) setName(f.provider);
  }

  async function browse() {
    const picked = await open({ directory: true, title: "Choose a folder for save backups" });
    if (typeof picked === "string") setPath(picked);
  }

  const config = (): BackendConfig => {
    switch (kind()) {
      case "local":
        return { kind: "local", path: path().trim() };
      case "webdav":
        return { kind: "webdav", url: url().trim(), username: user().trim() };
      case "s3":
        return {
          kind: "s3",
          endpoint: endpoint().trim(),
          region: region().trim(),
          bucket: bucket().trim(),
          prefix: prefix().trim(),
          access_key_id: keyId().trim(),
          path_style: pathStyle(),
        };
    }
  };

  const valid = () => {
    if (encrypt() && (pass().length < 8 || pass() !== pass2())) return false;
    switch (kind()) {
      case "local":
        return path().trim().length > 2;
      case "webdav":
        return /^https?:\/\//.test(url().trim()) && !!user().trim() && !!secret();
      case "s3":
        return /^https?:\/\//.test(endpoint().trim()) && !!bucket().trim() && !!keyId().trim() && !!secret();
    }
  };

  async function add() {
    setBusy(true);
    setError(null);
    try {
      const c = config();
      const fallbackName = c.kind === "local" ? "Folder" : c.kind === "webdav" ? "WebDAV" : `S3 ${bucket().trim()}`;
      const added = await api.addBackend({
        name: name().trim() || fallbackName,
        config: c,
        secret: kind() === "local" ? null : secret(),
        passphrase: encrypt() ? pass() : null,
      });
      props.onDone(added);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div class="add-backend">
      <div class="segmented" role="radiogroup" aria-label="Location type">
        <For each={["local", "webdav", "s3"] as Kind[]}>
          {(k) => (
            <button role="radio" aria-checked={kind() === k} classList={{ active: kind() === k }} onClick={() => setKind(k)}>
              {KIND_LABEL[k]}
            </button>
          )}
        </For>
      </div>

      <Switch>
        <Match when={kind() === "local"}>
          <Show when={props.syncFolders.length > 0}>
            <div class="preset-row">
              <span class="muted">Found on this PC:</span>
              <For each={props.syncFolders}>
                {(f) => (
                  <button class="btn" title={f.path} onClick={() => usePreset(f)}>
                    {f.provider}
                  </button>
                )}
              </For>
            </div>
          </Show>
          <label>
            <span>Folder</span>
            <div class="input-row">
              <input value={path()} onInput={(e) => setPath(e.currentTarget.value)} placeholder="e.g. D:\Backups or a NAS share" spellcheck={false} />
              <button class="btn" onClick={browse}>
                Browse
              </button>
            </div>
          </label>
        </Match>
        <Match when={kind() === "webdav"}>
          <label>
            <span>WebDAV URL</span>
            <input
              value={url()}
              onInput={(e) => setUrl(e.currentTarget.value)}
              placeholder="https://cloud.example.com/remote.php/dav/files/me/Game%20Saves/"
              spellcheck={false}
            />
          </label>
          <label>
            <span>User name</span>
            <input value={user()} onInput={(e) => setUser(e.currentTarget.value)} autocomplete="off" spellcheck={false} />
          </label>
          <label>
            <span>Password (for Nextcloud, an app password)</span>
            <input type="password" value={secret()} onInput={(e) => setSecret(e.currentTarget.value)} autocomplete="off" />
          </label>
        </Match>
        <Match when={kind() === "s3"}>
          <label>
            <span>Endpoint</span>
            <input
              value={endpoint()}
              onInput={(e) => setEndpoint(e.currentTarget.value)}
              placeholder="https://s3.eu-central-1.amazonaws.com (or MinIO, R2, B2…)"
              spellcheck={false}
            />
          </label>
          <div class="field-pair">
            <label>
              <span>Region</span>
              <input value={region()} onInput={(e) => setRegion(e.currentTarget.value)} spellcheck={false} />
            </label>
            <label>
              <span>Bucket</span>
              <input value={bucket()} onInput={(e) => setBucket(e.currentTarget.value)} spellcheck={false} />
            </label>
          </div>
          <label>
            <span>Folder in the bucket (optional)</span>
            <input value={prefix()} onInput={(e) => setPrefix(e.currentTarget.value)} placeholder="game-saves" spellcheck={false} />
          </label>
          <div class="field-pair">
            <label>
              <span>Access key ID</span>
              <input value={keyId()} onInput={(e) => setKeyId(e.currentTarget.value)} autocomplete="off" spellcheck={false} />
            </label>
            <label>
              <span>Secret access key</span>
              <input type="password" value={secret()} onInput={(e) => setSecret(e.currentTarget.value)} autocomplete="off" />
            </label>
          </div>
          <label class="toggle">
            <input type="checkbox" checked={pathStyle()} onChange={(e) => setPathStyle(e.currentTarget.checked)} />
            Path-style URLs (MinIO and most self-hosted servers)
          </label>
        </Match>
      </Switch>

      <label>
        <span>Name</span>
        <input value={name()} onInput={(e) => setName(e.currentTarget.value)} placeholder={KIND_LABEL[kind()]} />
      </label>

      <label class="toggle">
        <input type="checkbox" checked={encrypt()} onChange={(e) => setEncrypt(e.currentTarget.checked)} />
        Encrypt backups with a passphrase
      </label>
      <Show when={encrypt()}>
        <div class="field-pair">
          <label>
            <span>Passphrase (8+ characters)</span>
            <input type="password" value={pass()} onInput={(e) => setPass(e.currentTarget.value)} autocomplete="new-password" />
          </label>
          <label>
            <span>Repeat</span>
            <input type="password" value={pass2()} onInput={(e) => setPass2(e.currentTarget.value)} autocomplete="new-password" />
          </label>
        </div>
        <p class="hint">
          Contents and game names are encrypted before they leave this PC. Use the same passphrase on your other PCs. It
          is not stored anywhere: if you forget it, these backups cannot be recovered.
        </p>
      </Show>
      <p class="hint">Passwords and keys are kept in the system keychain, never in the launcher's files.</p>

      <Show when={error()}>
        <p class="error-text">{error()}</p>
      </Show>
      <div class="action-row end">
        <button class="btn" disabled={busy()} onClick={() => props.onDone(null)}>
          Cancel
        </button>
        <button class="btn btn-primary" disabled={busy() || !valid()} onClick={add}>
          {busy() ? "Connecting…" : "Add"}
        </button>
      </div>
    </div>
  );
}
