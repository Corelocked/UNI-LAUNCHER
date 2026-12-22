import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { For, Match, Show, Switch, createResource, createSignal, onCleanup, onMount } from "solid-js";
import { api, events } from "../api";
import { relativeTime } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import { AUTO_CHECK_KEY, updates } from "../updates";
import { applyTheme } from "../theme";
import type { AccountView, PlatformId, Theme, WindowEffect } from "../types";
import { PlatformBadge } from "./PlatformBadge";
import { SavesTab } from "./SavesSettings";

type Tab = "accounts" | "appearance" | "activity" | "saves" | "library";

const TABS: { id: Tab; label: string }[] = [
  { id: "accounts", label: "Accounts" },
  { id: "appearance", label: "Appearance" },
  { id: "activity", label: "Activity" },
  { id: "saves", label: "Cloud saves" },
  { id: "library", label: "Library" },
];

export function SettingsDialog(props: { initialTab: Tab }) {
  const [tab, setTab] = createSignal<Tab>(props.initialTab);
  const close = () => store.setSettingsOpen(null);

  onMount(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && close();
    window.addEventListener("keydown", onKey);
    onCleanup(() => window.removeEventListener("keydown", onKey));
  });

  return (
    <div class="modal-backdrop" onClick={(e) => e.target === e.currentTarget && close()}>
      <div class="modal settings" role="dialog" aria-label="Settings">
        <div class="settings-head">
          <h3>Settings</h3>
          <div class="tabs" role="tablist">
            <For each={TABS}>
              {(t) => (
                <button role="tab" aria-selected={tab() === t.id} classList={{ active: tab() === t.id }} onClick={() => setTab(t.id)}>
                  {t.label}
                </button>
              )}
            </For>
          </div>
          <button class="icon-btn-flat" title="Close (Esc)" onClick={close}>
            ✕
          </button>
        </div>
        <div class="settings-body">
          <Switch>
            <Match when={tab() === "accounts"}>
              <AccountsTab />
            </Match>
            <Match when={tab() === "appearance"}>
              <AppearanceTab />
            </Match>
            <Match when={tab() === "activity"}>
              <ActivityTab />
            </Match>
            <Match when={tab() === "saves"}>
              <SavesTab />
            </Match>
            <Match when={tab() === "library"}>
              <LibraryTab />
            </Match>
          </Switch>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- accounts

function LinkedAccounts(props: { platform: PlatformId }) {
  const linked = () => store.accounts().filter((a) => a.platform === props.platform);

  async function unlink(a: AccountView) {
    const yes = await ask(
      `Unlink ${a.display_name ?? a.account_id}? Its stored credential is deleted from the system keychain and owned-but-not-installed games disappear from the library.`,
      { title: "Unlink account", kind: "warning" },
    );
    if (!yes) return;
    await store.act(() => api.unlinkAccount(a.id), "Account unlinked");
    await store.refreshAccounts();
  }

  return (
    <For each={linked()}>
      {(a) => (
        <div class="account-row">
          <div class="account-info">
            <strong>{a.display_name ?? a.account_id}</strong>
            <small class="muted">
              {a.owned_count} owned · synced {relativeTime(a.last_sync)}
            </small>
            <Show when={a.last_error}>
              <small class="error-text">Last sync failed: {a.last_error}</small>
            </Show>
          </div>
          <button class="btn btn-danger" onClick={() => unlink(a)}>
            Unlink
          </button>
        </div>
      )}
    </For>
  );
}

function SteamLink() {
  const [locals] = createResource(() => api.steamLocalAccounts().catch(() => []));
  const [steamId, setSteamId] = createSignal("");
  const [key, setKey] = createSignal("");
  const [busy, setBusy] = createSignal(false);

  const chosenId = () => steamId() || locals()?.find((a) => a.most_recent)?.steam_id || locals()?.[0]?.steam_id || "";
  const valid = () => /^7656119\d{10}$/.test(chosenId().trim()) && /^[0-9a-fA-F]{32}$/.test(key().trim());

  async function link() {
    setBusy(true);
    try {
      const r = await api.linkAccount("steam", { kind: "steam_web_api", steam_id: chosenId().trim(), api_key: key().trim() });
      setKey("");
      store.toast(r.error ? `Linked, but sync failed: ${r.error}` : `Steam linked · ${r.owned} owned games`, r.error ? "error" : "info");
    } catch (e) {
      store.toast(String(e), "error");
    } finally {
      setBusy(false);
      await Promise.all([store.refresh(), store.refreshAccounts()]);
    }
  }

  return (
    <section class="settings-card">
      <header>
        <PlatformBadge platform="steam" size="md" />
        <div>
          <h4>Steam</h4>
          <small class="tier tier-official">Official Steam Web API</small>
        </div>
      </header>
      <LinkedAccounts platform="steam" />
      <Show when={!store.accounts().some((a) => a.platform === "steam")}>
        <p class="hint">
          Adds owned-but-uninstalled games and playtime. Your Steam profile's “Game details” must be visible to the API key
          (public, or the key belongs to the same account).
        </p>
        <label>
          <span>Account</span>
          <Show
            when={(locals() ?? []).length > 0}
            fallback={
              <input placeholder="SteamID64 (7656119…)" value={steamId()} onInput={(e) => setSteamId(e.currentTarget.value)} />
            }
          >
            <select class="select" value={chosenId()} onChange={(e) => setSteamId(e.currentTarget.value)}>
              <For each={locals()}>
                {(a) => (
                  <option value={a.steam_id}>
                    {a.persona_name ?? a.steam_id} ({a.steam_id})
                  </option>
                )}
              </For>
            </select>
          </Show>
        </label>
        <label>
          <span>Web API key</span>
          <div class="input-row">
            <input
              type="password"
              autocomplete="off"
              placeholder="32-character key"
              value={key()}
              onInput={(e) => setKey(e.currentTarget.value)}
              spellcheck={false}
            />
            <button class="btn" onClick={() => api.openExternal("https://steamcommunity.com/dev/apikey")}>
              Get a key ↗
            </button>
          </div>
        </label>
        <p class="hint">The key is stored in the system keychain only, never in the library database.</p>
        <div class="action-row end">
          <button class="btn btn-primary" disabled={!valid() || busy()} onClick={link}>
            {busy() ? "Linking…" : "Link Steam"}
          </button>
        </div>
      </Show>
    </section>
  );
}

function EpicLink() {
  const optInKey = "unofficial_enabled:epic";
  const enabled = () => store.settings()[optInKey] === true;
  const [code, setCode] = createSignal("");
  const [busy, setBusy] = createSignal(false);

  async function toggle(on: boolean) {
    if (on) {
      const yes = await ask(
        "Epic has no public API for third-party launchers. This uses the same sign-in flow the Epic launcher uses. It is read-only (library list only) and is widely used by open-source launchers, but Epic does not officially support it and could change or block it at any time. Enable?",
        { title: "Enable unofficial Epic integration", kind: "warning" },
      );
      if (!yes) return;
    }
    await store.setSetting(optInKey, on).catch((e) => store.toast(String(e), "error"));
  }

  async function signIn() {
    try {
      await api.openExternal(await api.epicLoginUrl());
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  async function link() {
    setBusy(true);
    try {
      const r = await api.linkAccount("epic", { kind: "epic_auth_code", code: code().trim() });
      setCode("");
      store.toast(r.error ? `Linked, but sync failed: ${r.error}` : `Epic linked · ${r.owned} owned games`, r.error ? "error" : "info");
    } catch (e) {
      store.toast(String(e), "error");
    } finally {
      setBusy(false);
      await Promise.all([store.refresh(), store.refreshAccounts()]);
    }
  }

  return (
    <section class="settings-card">
      <header>
        <PlatformBadge platform="epic" size="md" />
        <div>
          <h4>Epic Games</h4>
          <small class="tier tier-unofficial">Unofficial · opt-in</small>
        </div>
        <label class="toggle header-toggle">
          <input type="checkbox" checked={enabled()} onChange={(e) => toggle(e.currentTarget.checked)} />
          Enabled
        </label>
      </header>
      <LinkedAccounts platform="epic" />
      <Show
        when={enabled()}
        fallback={<p class="hint">Installed Epic games are always detected locally. Enable this to also list games you own but haven't installed.</p>}
      >
        <Show when={!store.accounts().some((a) => a.platform === "epic")}>
          <ol class="steps">
            <li>
              <button class="btn" onClick={signIn}>
                Sign in on epicgames.com ↗
              </button>
            </li>
            <li>After signing in, the page shows a short JSON text. Copy all of it (or just the authorizationCode value).</li>
            <li>
              <div class="input-row">
                <input
                  type="password"
                  autocomplete="off"
                  placeholder="Paste here"
                  value={code()}
                  onInput={(e) => setCode(e.currentTarget.value)}
                  spellcheck={false}
                />
                <button class="btn btn-primary" disabled={!code().trim() || busy()} onClick={link}>
                  {busy() ? "Linking…" : "Link"}
                </button>
              </div>
            </li>
          </ol>
          <p class="hint">
            The code is single-use and expires in a few minutes. Only the resulting refresh token is kept, in the system
            keychain. Never paste this code anywhere else.
          </p>
        </Show>
      </Show>
    </section>
  );
}

const LOCAL_ONLY: { platform: PlatformId; note: string }[] = [
  { platform: "riot", note: "No public account API for third-party launchers. Installed games are detected locally." },
  { platform: "xbox", note: "Account linking (Xbox Live sign-in) arrives with friends and presence in a later milestone." },
  { platform: "minecraft", note: "Detected locally from the Minecraft Launcher; no account needed." },
  { platform: "curseforge", note: "Modpack instances are detected locally; no account needed." },
  { platform: "oneclient", note: "OneClient instances are read locally; its sign-in data is never touched." },
];

function AccountsTab() {
  const [syncing, setSyncing] = createSignal(false);
  async function syncNow() {
    setSyncing(true);
    try {
      const reports = await api.syncAccounts();
      const failed = reports.filter((r) => r.error);
      store.toast(failed.length ? `${failed.length} account(s) failed to sync` : "Accounts synced", failed.length ? "error" : "info");
    } catch (e) {
      store.toast(String(e), "error");
    } finally {
      setSyncing(false);
      await Promise.all([store.refresh(), store.refreshAccounts()]);
    }
  }

  return (
    <div class="settings-stack">
      <div class="settings-intro">
        <p class="hint">
          Linking an account adds games you own but haven't installed. Credentials live in the OS keychain; nothing is
          sent anywhere except the platform's own servers.
        </p>
        <Show when={store.accounts().length > 0}>
          <button class="btn" disabled={syncing()} onClick={syncNow}>
            <span classList={{ spin: syncing() }}>⟳</span> Sync now
          </button>
        </Show>
      </div>
      <SteamLink />
      <EpicLink />
      <section class="settings-card">
        <h4>Local only</h4>
        <For each={LOCAL_ONLY}>
          {(p) => (
            <div class="local-row">
              <PlatformBadge platform={p.platform} />
              <div>
                <strong>{PLATFORMS[p.platform].name}</strong>
                <small class="muted">{p.note}</small>
              </div>
            </div>
          )}
        </For>
      </section>
    </div>
  );
}

// ---------------------------------------------------------------- appearance

const COLOR_LABELS: [string, string][] = [
  ["bg", "Background"],
  ["bg-elev", "Panels"],
  ["bg-elev-2", "Inputs"],
  ["bg-hover", "Hover"],
  ["border", "Borders"],
  ["text", "Text"],
  ["text-muted", "Muted text"],
  ["accent", "Accent"],
  ["accent-text", "On accent"],
  ["danger", "Danger"],
];

/** `<input type=color>` only understands #rrggbb; other values stay editable as text. */
const HEX = /^#[0-9a-fA-F]{6}$/;

function ThemeEditor(props: { initial: Theme; builtin: boolean; onSaved: (t: Theme) => void; onCancel: () => void }) {
  // Built-ins are read-only: customizing one saves a renamed copy.
  const start = structuredClone(props.initial);
  if (props.builtin) {
    start.name = `${start.name} (custom)`;
    start.author = null;
  }
  const [draft, setDraft] = createSignal<Theme>(start);
  const [busy, setBusy] = createSignal(false);

  function update(fn: (t: Theme) => void) {
    const next = structuredClone(draft());
    fn(next);
    setDraft(next);
    applyTheme(next); // live preview
  }

  async function setEffect(effect: WindowEffect) {
    update((t) => (t.window.effect = effect));
    await api.previewEffect(effect).catch((e) => store.toast(String(e), "error"));
  }

  async function pickBackground() {
    const path = await open({ multiple: false, filters: [{ name: "Images", extensions: ["png", "jpg", "jpeg", "webp"] }] });
    if (typeof path !== "string") return;
    try {
      const url = await api.backgroundFromFile(path);
      update((t) => (t.background.image = url));
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  async function saveDraft() {
    setBusy(true);
    try {
      const saved = await api.saveTheme(draft());
      const active = await api.setActiveTheme(saved.id);
      applyTheme(active);
      props.onSaved(active);
    } catch (e) {
      store.toast(String(e), "error");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div class="theme-editor">
      <div class="editor-grid">
        <label>
          <span>Name</span>
          <input value={draft().name} maxLength={60} onInput={(e) => update((t) => (t.name = e.currentTarget.value))} />
        </label>
        <label>
          <span>Base</span>
          <select class="select" value={draft().base} onChange={(e) => update((t) => (t.base = e.currentTarget.value as Theme["base"]))}>
            <option value="dark">Dark</option>
            <option value="light">Light</option>
          </select>
        </label>
      </div>

      <div class="section-label">Colors</div>
      <div class="color-grid">
        <For each={COLOR_LABELS}>
          {([token, label]) => (
            <label class="color-field">
              <span>{label}</span>
              <div class="input-row">
                <input
                  type="color"
                  value={HEX.test(draft().colors[token] ?? "") ? draft().colors[token] : "#000000"}
                  onInput={(e) => update((t) => (t.colors[token] = e.currentTarget.value))}
                />
                <input
                  value={draft().colors[token] ?? ""}
                  placeholder="default"
                  spellcheck={false}
                  onChange={(e) =>
                    update((t) => {
                      const v = e.currentTarget.value.trim();
                      if (v) t.colors[token] = v;
                      else delete t.colors[token];
                    })
                  }
                />
              </div>
            </label>
          )}
        </For>
      </div>

      <div class="section-label">Typography & shape</div>
      <div class="editor-grid">
        <label class="span-2">
          <span>Font family</span>
          <input
            value={draft().typography.font ?? ""}
            placeholder='"Segoe UI Variable Text", system-ui, sans-serif'
            spellcheck={false}
            onChange={(e) => update((t) => (t.typography.font = e.currentTarget.value.trim() || null))}
          />
        </label>
        <label>
          <span>Font size · {draft().typography.size ?? 14}px</span>
          <input
            type="range"
            min="12"
            max="18"
            step="1"
            value={draft().typography.size ?? 14}
            onInput={(e) => update((t) => (t.typography.size = Number(e.currentTarget.value)))}
          />
        </label>
        <label>
          <span>Corner radius · {draft().shape.radius ?? 10}px</span>
          <input
            type="range"
            min="0"
            max="24"
            step="1"
            value={draft().shape.radius ?? 10}
            onInput={(e) => update((t) => (t.shape.radius = Number(e.currentTarget.value)))}
          />
        </label>
        <label>
          <span>Card shape</span>
          <select
            class="select"
            value={draft().shape.card_aspect ?? "2/3"}
            onChange={(e) => update((t) => (t.shape.card_aspect = e.currentTarget.value))}
          >
            <option value="2/3">Box art (2:3)</option>
            <option value="3/4">Portrait (3:4)</option>
            <option value="1/1">Square (1:1)</option>
            <option value="16/9">Wide (16:9)</option>
          </select>
        </label>
        <label>
          <span>Window effect (Windows 11)</span>
          <select class="select" value={draft().window.effect} onChange={(e) => setEffect(e.currentTarget.value as WindowEffect)}>
            <option value="none">None</option>
            <option value="mica">Mica</option>
            <option value="acrylic">Acrylic</option>
          </select>
        </label>
      </div>
      <Show when={draft().window.effect !== "none"}>
        <p class="hint">Window effects show through translucent colors only, e.g. a background of rgba(20, 22, 28, 0.55).</p>
      </Show>

      <div class="section-label">Background image</div>
      <div class="editor-grid">
        <div class="action-row span-2">
          <button class="btn" onClick={pickBackground}>
            Choose image…
          </button>
          <Show when={draft().background.image}>
            <button class="btn" onClick={() => update((t) => (t.background.image = null))}>
              Remove
            </button>
          </Show>
        </div>
        <Show when={draft().background.image}>
          <label>
            <span>Blur · {draft().background.blur}px</span>
            <input
              type="range"
              min="0"
              max="40"
              value={draft().background.blur}
              onInput={(e) => update((t) => (t.background.blur = Number(e.currentTarget.value)))}
            />
          </label>
          <label>
            <span>Opacity · {Math.round(draft().background.opacity * 100)}%</span>
            <input
              type="range"
              min="0"
              max="100"
              value={Math.round(draft().background.opacity * 100)}
              onInput={(e) => update((t) => (t.background.opacity = Number(e.currentTarget.value) / 100))}
            />
          </label>
        </Show>
      </div>

      <details class="launch-opts">
        <summary>Custom CSS</summary>
        <textarea
          class="code"
          rows="8"
          spellcheck={false}
          placeholder=".card-title { letter-spacing: 0.02em; }"
          value={draft().css ?? ""}
          onChange={(e) => update((t) => (t.css = e.currentTarget.value.trim() ? e.currentTarget.value : null))}
        />
        <p class="hint">Remote resources (@import, url(http…)) are rejected. Changes apply when you leave the field.</p>
      </details>

      <div class="action-row end">
        <button class="btn" onClick={props.onCancel}>
          Cancel
        </button>
        <button class="btn btn-primary" disabled={busy() || !draft().name.trim()} onClick={saveDraft}>
          {props.builtin ? "Save as new theme" : "Save"}
        </button>
      </div>
    </div>
  );
}

function AppearanceTab() {
  const [themes, { refetch }] = createResource(() => api.themes());
  const [active, { mutate: setActive, refetch: refetchActive }] = createResource(() => api.activeTheme());
  const [editing, setEditing] = createSignal<{ theme: Theme; builtin: boolean } | null>(null);

  onMount(() => {
    const un = events.themesListed(() => {
      void refetch();
      void refetchActive();
    });
    onCleanup(() => {
      void un.then((f) => f());
      // Leaving mid-edit discards the preview.
      if (editing()) void api.activeTheme().then(applyTheme);
    });
  });

  async function activate(id: string) {
    try {
      const t = await api.setActiveTheme(id);
      applyTheme(t);
      setActive(t);
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  async function edit(id: string, builtin: boolean) {
    try {
      setEditing({ theme: await api.theme(id), builtin });
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  async function cancelEdit() {
    setEditing(null);
    const t = await api.activeTheme();
    applyTheme(t);
  }

  async function importTheme() {
    const path = await open({ multiple: false, filters: [{ name: "Theme", extensions: ["theme", "json", "toml"] }] });
    if (typeof path !== "string") return;
    try {
      const t = await api.importTheme(path);
      await refetch();
      store.toast(`Imported “${t.name}”`);
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  async function exportTheme(id: string, name: string) {
    const path = await save({ defaultPath: `${name.replace(/[^\w\- ]+/g, "").trim() || "theme"}.theme`, filters: [{ name: "Theme", extensions: ["theme"] }] });
    if (!path) return;
    try {
      await api.exportTheme(id, path);
      store.toast("Theme exported");
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  async function remove(id: string, name: string) {
    const yes = await ask(`Delete the theme “${name}”?`, { title: "Delete theme", kind: "warning" });
    if (!yes) return;
    try {
      await api.deleteTheme(id);
      await refetch();
      const t = await api.activeTheme();
      applyTheme(t);
      setActive(t);
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  return (
    <Show
      when={editing()}
      fallback={
        <div class="settings-stack">
          <div class="theme-gallery">
            <For each={themes()}>
              {(t) => (
                <div class="theme-tile" classList={{ active: active()?.id === t.id }}>
                  <button class="theme-swatch" onClick={() => activate(t.id)} title={`Use ${t.name}`}>
                    <span style={{ background: t.swatch[0] }} />
                    <span style={{ background: t.swatch[1] }} />
                    <span style={{ background: t.swatch[2] }} />
                    <span style={{ background: t.swatch[3] }} />
                  </button>
                  <div class="theme-meta">
                    <strong>{t.name}</strong>
                    <small class="muted">{t.builtin ? "Built-in" : (t.author ?? "Custom")}</small>
                  </div>
                  <div class="theme-actions">
                    <button class="icon-btn-flat" title={t.builtin ? "Customize (creates a copy)" : "Edit"} onClick={() => edit(t.id, t.builtin)}>
                      ✎
                    </button>
                    <button class="icon-btn-flat" title="Export .theme" onClick={() => exportTheme(t.id, t.name)}>
                      ⇪
                    </button>
                    <Show when={!t.builtin}>
                      <button class="icon-btn-flat" title="Delete" onClick={() => remove(t.id, t.name)}>
                        ✕
                      </button>
                    </Show>
                  </div>
                </div>
              )}
            </For>
          </div>
          <div class="action-row">
            <button class="btn" onClick={importTheme}>
              Import .theme…
            </button>
            <button class="btn" onClick={() => api.openThemesFolder().catch((e) => store.toast(String(e), "error"))}>
              Open themes folder
            </button>
          </div>
          <p class="hint">Theme files edited in the themes folder are picked up live.</p>
        </div>
      }
    >
      {(ed) => (
        <ThemeEditor
          initial={ed().theme}
          builtin={ed().builtin}
          onCancel={cancelEdit}
          onSaved={(t) => {
            setEditing(null);
            setActive(t);
            void refetch();
            store.toast(`Saved “${t.name}”`);
          }}
        />
      )}
    </Show>
  );
}

// ---------------------------------------------------------------- activity

function ActivityTab() {
  const get = <T,>(k: string, d: T): T => (store.settings()[k] as T | undefined) ?? d;
  const set = (k: string, v: unknown) => store.setSetting(k, v).catch((e) => store.toast(String(e), "error"));
  const [discord, { refetch }] = createResource(() => api.discordState());
  const [clientId, setClientId] = createSignal(get("discord:client_id", ""));
  onMount(() => {
    // Connection status changes in the background; poll while this tab is open.
    const t = window.setInterval(() => void refetch(), 3000);
    onCleanup(() => window.clearInterval(t));
  });

  async function saveClientId() {
    try {
      await store.setSetting("discord:client_id", clientId().trim());
      store.toast("Discord application ID saved");
      void refetch();
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  const statusText = () => {
    const st = discord()?.status;
    if (!get("discord:enabled", false)) return "Off";
    if (!/^\d{17,20}$/.test(get("discord:client_id", ""))) return "Needs an application ID";
    if (get("discord:stealth", false)) return "Stealth mode: nothing is shared";
    switch (st?.state) {
      case "connected":
        return st.user ? `Showing your game as ${st.user}` : "Showing your game";
      case "error":
        return st.message;
      case "idle":
        return "Ready: shows up when you start a game";
      default:
        return "Starting…";
    }
  };

  return (
    <div class="settings-stack">
      <section class="settings-card">
        <h4>Playtime tracking</h4>
        <label class="toggle">
          <input
            type="checkbox"
            checked={get("tracker:enabled", true)}
            onChange={(e) => set("tracker:enabled", e.currentTarget.checked)}
          />
          Record play sessions for games in the library
        </label>
        <p class="hint">
          Detects games however they were started by checking which programs are running every few seconds. It only
          reads program names and locations, never game memory, so it is safe with anti-cheat (Vanguard, EAC, BattlEye).
        </p>
        <label>
          <span>Count time as idle after no keyboard, mouse or controller input for</span>
          <select
            class="select"
            value={String(get("tracker:idle_minutes", 5))}
            onChange={(e) => set("tracker:idle_minutes", Number(e.currentTarget.value))}
          >
            <option value="0">Never (count all time)</option>
            <option value="2">2 minutes</option>
            <option value="5">5 minutes</option>
            <option value="10">10 minutes</option>
            <option value="15">15 minutes</option>
            <option value="30">30 minutes</option>
          </select>
        </label>
        <p class="hint">
          Idle time is kept separately and left out of playtime. Platform totals (like Steam's) are combined with
          tracked time without counting anything twice.
        </p>
      </section>

      <section class="settings-card">
        <header>
          <div>
            <h4>Discord Rich Presence</h4>
            <small class="muted">{statusText()}</small>
          </div>
          <label class="toggle header-toggle">
            <input
              type="checkbox"
              checked={get("discord:enabled", false)}
              onChange={async (e) => {
                await set("discord:enabled", e.currentTarget.checked);
                void refetch();
              }}
            />
            Enabled
          </label>
        </header>
        <p class="hint">
          Shows what you play on your Discord profile, for every platform, through the Discord app running on this PC.
          No Discord login or token is involved.
        </p>
        <Show when={get("discord:enabled", false)}>
          <ol class="steps">
            <li>
              <button class="btn" onClick={() => api.openExternal("https://discord.com/developers/applications")}>
                Open the Discord Developer Portal ↗
              </button>
            </li>
            <li>
              Create a <strong>New Application</strong>. Its name is what Discord shows after “Playing”, e.g. “Games”;
              the actual game title appears on the line below it.
            </li>
            <li>
              Copy the <strong>Application ID</strong> and paste it here:
              <div class="input-row">
                <input
                  placeholder="e.g. 1234567890123456789"
                  value={clientId()}
                  onInput={(e) => setClientId(e.currentTarget.value)}
                  inputMode="numeric"
                  spellcheck={false}
                />
                <button
                  class="btn btn-primary"
                  disabled={!/^\d{17,20}$/.test(clientId().trim()) || clientId().trim() === get("discord:client_id", "")}
                  onClick={saveClientId}
                >
                  Save
                </button>
              </div>
            </li>
          </ol>

          <div class="section-label">Privacy</div>
          <label class="toggle">
            <input
              type="checkbox"
              checked={get("discord:show_title", true)}
              onChange={(e) => set("discord:show_title", e.currentTarget.checked)}
            />
            Show the game's name and artwork (off: “Playing a game”)
          </label>
          <label class="toggle">
            <input
              type="checkbox"
              checked={get("discord:show_platform", true)}
              onChange={(e) => set("discord:show_platform", e.currentTarget.checked)}
            />
            Show the platform (“on Steam”)
          </label>
          <label class="toggle">
            <input
              type="checkbox"
              checked={get("discord:show_elapsed", true)}
              onChange={(e) => set("discord:show_elapsed", e.currentTarget.checked)}
            />
            Show elapsed time
          </label>
          <label class="toggle">
            <input
              type="checkbox"
              checked={get("discord:stealth", false)}
              onChange={(e) => set("discord:stealth", e.currentTarget.checked)}
            />
            Stealth mode: share nothing for now (also in the tray menu)
          </label>
          <p class="hint">Individual games can be hidden from Discord in their detail panel.</p>
        </Show>
      </section>
    </div>
  );
}

// ---------------------------------------------------------------- library

function LibraryTab() {
  const [hasKey, { refetch }] = createResource(() => api.sgdbKeyPresent());
  const [key, setKey] = createSignal("");
  const flag = (k: string) => store.settings()[k] !== false; // both default to on

  async function saveKey(value: string | null) {
    try {
      await api.sgdbKeySet(value);
      setKey("");
      await refetch();
      store.toast(value ? "SteamGridDB key saved; fetching missing artwork" : "SteamGridDB key removed");
    } catch (e) {
      store.toast(String(e), "error");
    }
  }

  async function setFlag(k: string, v: boolean) {
    await store.setSetting(k, v).catch((e) => store.toast(String(e), "error"));
  }

  return (
    <div class="settings-stack">
      <section class="settings-card">
        <h4>About & updates</h4>
        <p>
          Uni Launcher {updates.version()}
          <Show when={updates.available()}>{(u) => <> · <strong>{u().version} is available</strong></>}</Show>
        </p>
        <label class="toggle">
          <input type="checkbox" checked={flag(AUTO_CHECK_KEY)} onChange={(e) => setFlag(AUTO_CHECK_KEY, e.currentTarget.checked)} />
          Check for new versions automatically
        </label>
        <div class="action-row">
          <Show
            when={updates.available()}
            fallback={
              <button class="btn" disabled={updates.checking()} onClick={() => updates.checkNow(true)}>
                {updates.checking() ? "Checking…" : "Check for updates"}
              </button>
            }
          >
            <button class="btn btn-primary" onClick={() => updates.setDialogOpen(true)}>
              Update now
            </button>
          </Show>
        </div>
        <p class="hint">Updates come from the project's GitHub releases and are verified with its signing key before installing.</p>
      </section>
      <section class="settings-card">
        <h4>Keep the library up to date</h4>
        <label class="toggle">
          <input type="checkbox" checked={flag("library:auto_sync")} onChange={(e) => setFlag("library:auto_sync", e.currentTarget.checked)} />
          Update the library automatically
        </label>
        <p class="hint">
          Installs, uninstalls and updates show up within seconds (Steam, Epic, Riot, CurseForge and OneClient install
          folders are watched). Linked accounts re-sync every 45 minutes, when you come back to the window, and a few
          minutes after you open a store page, so new purchases and claimed free games appear on their own.
        </p>
      </section>
      <section class="settings-card">
        <h4>Window</h4>
        <label class="toggle">
          <input type="checkbox" checked={flag("close_to_tray")} onChange={(e) => setFlag("close_to_tray", e.currentTarget.checked)} />
          Closing the window keeps the launcher in the tray
        </label>
        <label class="toggle">
          <input
            type="checkbox"
            checked={flag("minimize_on_launch")}
            onChange={(e) => setFlag("minimize_on_launch", e.currentTarget.checked)}
          />
          Close the window to the tray when a game starts
        </label>
        <p class="hint">In the tray the window is fully unloaded, so the launcher uses almost no memory while you play.</p>
      </section>

      <section class="settings-card">
        <h4>Artwork</h4>
        <p class="hint">
          Steam artwork is fetched automatically. For other games (Riot, Minecraft, manual entries), add a free SteamGridDB
          API key.
        </p>
        <Show
          when={!hasKey()}
          fallback={
            <div class="account-row">
              <span>SteamGridDB key saved in the system keychain.</span>
              <button class="btn btn-danger" onClick={() => saveKey(null)}>
                Remove
              </button>
            </div>
          }
        >
          <div class="input-row">
            <input
              type="password"
              autocomplete="off"
              placeholder="SteamGridDB API key"
              value={key()}
              onInput={(e) => setKey(e.currentTarget.value)}
              spellcheck={false}
            />
            <button class="btn" onClick={() => api.openExternal("https://www.steamgriddb.com/profile/preferences/api")}>
              Get a key ↗
            </button>
            <button class="btn btn-primary" disabled={!/^[0-9a-fA-F]{32}$/.test(key().trim())} onClick={() => saveKey(key().trim())}>
              Save
            </button>
          </div>
        </Show>
      </section>
    </div>
  );
}
