import { open, save } from "@tauri-apps/plugin-dialog";
import { ask } from "../dialogs";
import { For, Match, Show, Switch, createResource, createSignal, onCleanup, onMount } from "solid-js";
import { api, events } from "../api";
import { relativeTime } from "../format";
import { PLATFORMS } from "../platforms";
import { store } from "../store";
import { applyTheme } from "../theme";
import type { AccountView, Density, LayoutMode, PlatformId, SettingsTab, SortKey, Theme, WindowEffect } from "../types";
import { AUTO_CHECK_KEY, updates } from "../updates";
import { Icon, type IconName } from "./Icon";
import { PlatformBadge } from "./PlatformBadge";
import { RegionSelect, StoreToggles } from "./StorePreferences";
import { SavesTab } from "./SavesSettings";
import { TaskbarTab } from "./TaskbarSettings";

function DesktopSettings() {
  let shortcut!: HTMLSelectElement;
  const [mode, setMode] = createSignal("off");
  const [busy, setBusy] = createSignal(false);
  const report = (e: unknown) => store.toast(String(e), "error");
  const [readingMode, setReadingMode] = createSignal(true);
  onMount(() => void api.startup().then((v) => setMode(v || "off")).catch(report).finally(() => setReadingMode(false)));
  async function configure(input: HTMLSelectElement, startup: boolean) {
    setBusy(true);
    try {
      if (startup) setMode(await api.startup(input.value));
      else {
        await api.shortcut(input.value);
        await store.reloadSettings();
      }
    } catch (e) {
      input.value = startup ? mode() : String(store.settings()["desktop:shortcut"] ?? "");
      report(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section class="settings-card">
      <h4>Startup &amp; quick launch</h4>
      <label class="setting-row">
        <span>Open launcher to</span>
        <select class="select" value={String(store.settings()["ui:start"] ?? "home")} onChange={(e) => savePreference("ui:start", e.currentTarget.value)}>
          <option value="home">Home</option>
          <option value="library">Library</option>
          <option value="activity">Activity</option>
          <option value="storage">Storage</option>
          <option value="store">Store</option>
          <option value="tv">Big Picture</option>
        </select>
      </label>
      <label class="setting-row">
        <span>Start with Windows</span>
        <select class="select" value={mode()} disabled={busy() || readingMode()} onChange={(e) => configure(e.currentTarget, true)}>
          <option value="off">Off</option>
          <option value="window">Open window</option>
          <option value="tray">Start in tray</option>
        </select>
      </label>
      <label class="setting-row">
        <span>Global shortcut</span>
        <select ref={shortcut} class="select" value={String(store.settings()["desktop:shortcut"] ?? "")} disabled={busy()} onChange={(e) => configure(e.currentTarget, false)}>
          <option value="">Off</option>
          <option>Ctrl+Alt+G</option>
          <option>Ctrl+Alt+U</option>
          <option>Ctrl+Alt+Space</option>
        </select>
      </label>
      <Show when={store.settings()["desktop:shortcut_unavailable"] === true}>
        <div class="action-row">
          <p class="hint" role="status">Windows couldn’t register this shortcut. Choose another or try again.</p>
          <button class="btn" disabled={busy()} onClick={() => configure(shortcut, false)}>Retry</button>
        </div>
      </Show>
    </section>
  );
}

function BackupSettings() {
  const [busy, setBusy] = createSignal(false);
  const report = (e: unknown) => store.toast(String(e), "error");
  async function transfer(restore: boolean) {
    setBusy(true);
    const filters = [{ name: "Uni library", extensions: ["unilib"] }];
    try {
      const path = restore ? await open({ filters }) : await save({ filters, defaultPath: "Library.unilib" });
      if (!path) return;
      if (restore) {
        if (!await ask("Merge this backup into your library? Matching games will use the saved preferences and artwork.", { title: "Restore library" })) return;
        const n = await api.restoreLibrary(path);
        await store.refresh();
        await store.reloadSettings();
        store.toast("Restored " + n + " games");
      } else {
        store.toast("Backed up " + await api.backupLibrary(path) + " games");
      }
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section class="settings-card">
      <h4>Library backup</h4>
      <p class="hint">Transfer your collections, play history, preferred copies and custom art. After restoring, relink manual executables and store accounts on this PC.</p>
      <div class="action-row">
        <button class="btn" disabled={busy()} onClick={() => transfer(false)}>Export library</button>
        <button class="btn" disabled={busy()} onClick={() => transfer(true)}>Restore library</button>
      </div>
    </section>
  );
}

const flag = (key: string) => store.settings()[key] !== false;
async function savePreference(key: string, value: unknown) {
  try {
    await store.setSetting(key, value);
    if (key === "ui:installed") store.setInstalledOnly(value === true);
    if (key === "ui:sort") store.setSort(value as SortKey);
  } catch (e) {
    store.toast(String(e), "error");
  }
}

function GeneralTab() {
  return (
    <div class="settings-stack">
      <DesktopSettings />
      <section class="settings-card">
        <h4>Window behavior</h4>
        <label class="toggle">
          <input type="checkbox" checked={flag("close_to_tray")} onChange={(e) => savePreference("close_to_tray", e.currentTarget.checked)} />
          Keep launcher running in tray when closed
        </label>
        <label class="toggle">
          <input
            type="checkbox"
            checked={flag("minimize_on_launch")}
            onChange={(e) => savePreference("minimize_on_launch", e.currentTarget.checked)}
          />
          Close window to tray when a game starts
        </label>
        <p class="hint">Closing to the tray frees window memory while tracking stays active. Big Picture has its own setting.</p>
      </section>

      <section class="settings-card">
        <h4>About & updates</h4>
        <p class="hint">
          Uni Launcher {updates.version()}
          <Show when={updates.available()}>{(u) => <> · <strong>{u().version} is available</strong></>}</Show>
        </p>
        <label class="toggle">
          <input type="checkbox" checked={flag(AUTO_CHECK_KEY)} onChange={(e) => savePreference(AUTO_CHECK_KEY, e.currentTarget.checked)} />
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
      </section>
    </div>
  );
}

function ControllerTab() {
  return (
    <div class="settings-stack">
      <section class="settings-card">
        <h4>Big Picture</h4>
        <label class="setting-row">
          <span>Button prompts</span>
          <select class="select" value={store.bpOverride() ?? ""}
            onChange={(e) => savePreference("ui:prompts", e.currentTarget.value || null)}>
            <option value="">Auto-detect</option>
            <option value="xbox">Xbox</option>
            <option value="playstation">PlayStation</option>
            <option value="nintendo">Nintendo</option>
            <option value="steam">Steam Deck</option>
          </select>
        </label>
        <p class="hint">Choose which button symbols to show. Button assignments stay the same.</p>
        <label class="setting-row">
          <span>Repeat speed when held</span>
          <select class="select" value={String(store.settings()["ui:repeat"] ?? "normal")}
            onChange={(e) => savePreference("ui:repeat", e.currentTarget.value)}>
            <option value="slow">Slow</option>
            <option value="normal">Normal</option>
            <option value="fast">Fast</option>
          </select>
        </label>
        <label class="toggle">
          <input type="checkbox" checked={flag("ui:haptics")} onChange={(e) => savePreference("ui:haptics", e.currentTarget.checked)} />
          Vibrate on launch and exit on supported controllers
        </label>
      </section>
      <section class="settings-card">
        <h4>While playing</h4>
        <label class="toggle">
          <input type="checkbox" checked={flag("ui:keep_tv")} onChange={(e) => savePreference("ui:keep_tv", e.currentTarget.checked)} />
          Keep Big Picture open when launching a game
        </label>
        <p class="hint">Keep your selection ready when you return. Turn this off to use the window behavior in General.</p>
      </section>
    </div>
  );
}

function StoreTab() {
  return (
    <div class="settings-stack">
      <section class="settings-card">
        <h4>Prices</h4>
        <label class="setting-row"><span>Store region</span><RegionSelect /></label>
        <p class="hint">Auto uses your system region. Wishlist targets are tied to the region you chose when saving them. Your store account determines checkout prices.</p>
      </section>
      <section class="settings-card">
        <h4>Refresh &amp; notifications</h4>
        <StoreToggles />
        <p class="hint">Alerts are checked when the Store refreshes. Enable background refresh to check periodically while the launcher is in the tray.</p>
        <p class="hint">Epic giveaways use a public feed and require no sign-in.</p>
      </section>
    </div>
  );
}

const TABS: { id: SettingsTab; label: string; icon: IconName; keywords: string }[] = [
  { id: "general", label: "General", icon: "settings", keywords: "startup windows open page tray quick launch shortcut close minimize updates version about" },
  { id: "taskbar", label: "Taskbar", icon: "desktop", keywords: "smooth start menu pill spotify discord downloads torrents battery batteries video wallpaper windows settings desktop shell winrust" },
  { id: "library", label: "Library", icon: "library", keywords: "games filters installed sort layout density sync art covers steamgriddb backup export restore home shelf play next" },
  { id: "accounts", label: "Accounts", icon: "user", keywords: "steam epic link sign in sync" },
  { id: "appearance", label: "Appearance", icon: "palette", keywords: "theme color background font window effects import" },
  { id: "controller", label: "Controller", icon: "controller", keywords: "big picture button prompts gamepad xbox playstation steam deck nintendo vibration haptics repeat" },
  { id: "store", label: "Store & alerts", icon: "gift", keywords: "region country currency prices notifications free games wishlist epic refresh" },
  { id: "activity", label: "Activity", icon: "activity", keywords: "tracker tracking time playtime idle discord privacy rich presence stealth" },
  { id: "saves", label: "Cloud saves", icon: "cloud", keywords: "backup snapshots sync folders retention" },
];

export function SettingsDialog(props: { initialTab: SettingsTab }) {
  const [tab, setTab] = createSignal<SettingsTab>(props.initialTab);
  let dialog!: HTMLDivElement;
  const [query, setQuery] = createSignal("");
  const matches = () => TABS.filter((item) => query().trim().toLowerCase().split(/\s+/)
    .every((word) => (item.label.toLowerCase() + " " + item.keywords).includes(word)));
  let body!: HTMLDivElement;
  let search!: HTMLInputElement;
  function selectTab(id: SettingsTab) {
    setTab(id);
    setQuery("");
    body.scrollTop = 0;
  }
  const close = () => store.setSettingsOpen(null);
  const activeTab = () => TABS.find((t) => t.id === tab()) ?? TABS[0];

  onMount(() => {
    const previous = document.activeElement;
    if (!store.tv()) search.focus();
    const onKey = (e: KeyboardEvent) => {
      if (!Array.from(document.querySelectorAll(".modal-backdrop")).at(-1)?.contains(body)) return;
      if (e.key === "Tab") {
        const controls = [...dialog.querySelectorAll<HTMLElement>("button:enabled, input:enabled, select:enabled, textarea:enabled, a[href], summary")]
          .filter(el => el.getClientRects().length > 0 && el.tabIndex >= 0);
        const first = controls[0], last = controls.at(-1);
        if (first && last && (!dialog.contains(document.activeElement) ||
            document.activeElement === (e.shiftKey ? first : last))) {
          e.preventDefault();
          (e.shiftKey ? last : first).focus();
        }
      }
      if (e.key === "Escape") {
        if (query()) setQuery("");
        else close();
      }
      if (e.ctrlKey && e.key === "f") {
        e.preventDefault();
        search.focus();
        search.select();
      }
    };
    window.addEventListener("keydown", onKey);
    onCleanup(() => {
      window.removeEventListener("keydown", onKey);
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus({ preventScroll: true });
    });
  });

  return (
    <div class="modal-backdrop" onClick={(e) => e.target === e.currentTarget && close()}>
      <div class="modal settings" ref={dialog} role="dialog" aria-modal="true" aria-label="Settings">
        <aside class="settings-nav">
          <h3 class="settings-nav-title">Settings</h3>
          <input class="settings-search" ref={search} placeholder="Find a setting" aria-label="Find a setting"
            value={query()} onInput={(e) => setQuery(e.currentTarget.value)}
            onKeyDown={(e) => {
              const first = matches()[0];
              if (first && e.key === "Enter") selectTab(first.id);
            }} />
          <div class="settings-nav-list" role="tablist" aria-orientation="vertical">
            <For each={matches()} fallback={<p class="hint">No matching sections</p>}>
              {(t) => (
                <button
                  role="tab"
                  class="settings-nav-btn"
                  aria-selected={tab() === t.id}
                  classList={{ active: tab() === t.id }}
                  onClick={() => selectTab(t.id)}
                >
                  <Icon name={t.icon} size={16} />
                  {t.label}
                </button>
              )}
            </For>
          </div>
          <div class="settings-nav-foot">Uni Launcher {updates.version()}</div>
        </aside>

        <div class="settings-pane">
          <header class="settings-head">
            <h3>{activeTab().label}</h3>
            <button class="icon-btn-flat" title="Close (Esc)" onClick={close}>
              <Icon name="close" size={16} />
            </button>
          </header>
          <div class="settings-body" ref={body} role="tabpanel" aria-label={activeTab().label}>
            <Switch>
              <Match when={tab() === "general"}><GeneralTab /></Match>
              <Match when={tab() === "taskbar"}><TaskbarTab /></Match>
              <Match when={tab() === "controller"}><ControllerTab /></Match>
              <Match when={tab() === "store"}><StoreTab /></Match>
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
    </div>
  );
}

// ---------------------------------------------------------------- accounts

function LinkedAccounts(props: { platform: PlatformId }) {
  const [retrying, setRetrying] = createSignal<number>();
  async function retry(id: number) {
    setRetrying(id);
    try {
      await store.act(() => api.retryAccount(id));
      await store.refreshAccounts();
    } finally {
      setRetrying(undefined);
    }
  }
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
              {a.owned_count} owned · Last successful sync {relativeTime(a.last_sync)}
            </small>
            <Show when={a.last_error}>
              <small class="error-text">Last sync failed: {a.last_error}</small>
            </Show>
          </div>
          <button class="btn" disabled={!!retrying()} onClick={() => retry(a.id)}>{retrying() === a.id ? "Syncing…" : "Retry sync"}</button>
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
              Get a key <Icon name="external" size={13} />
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
                Sign in on epicgames.com <Icon name="external" size={13} />
              </button>
            </li>
            <li>After signing in, copy the short JSON text (or just the authorizationCode value).</li>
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
            The code is single-use and expires in a few minutes. Only the resulting refresh token is kept in the system
            keychain.
          </p>
        </Show>
      </Show>
    </section>
  );
}

const LOCAL_ONLY: { platform: PlatformId; note: string }[] = [
  { platform: "riot", note: "No public account API for third-party launchers. Installed games are detected locally." },
  { platform: "xbox", note: "Account linking (Xbox Live sign-in) arrives in a later milestone." },
  { platform: "minecraft", note: "Detected locally from the Minecraft Launcher; no account needed." },
  { platform: "curseforge", note: "Modpack instances are detected locally; no account needed." },
  { platform: "oneclient", note: "OneClient instances are read locally; its sign-in data is never touched." },
  { platform: "modrinth", note: "Modrinth App instances are read from its local database and started directly." },
  { platform: "prism", note: "Prism Launcher instances are read locally and started directly." },
  { platform: "multimc", note: "MultiMC instances are read locally and started directly. MultiMC has no installer, so it is looked for in the usual folders." },
  { platform: "atlauncher", note: "ATLauncher instances are read locally and started directly." },
  { platform: "gdlauncher", note: "GDLauncher instances are read locally; playing one opens GDLauncher." },
  { platform: "ftb", note: "FTB App instances are read locally and started through the app." },
  { platform: "technic", note: "Technic modpacks are read locally; playing one opens the Technic Launcher." },
  { platform: "gog", note: "Installed games are detected locally (GOG Galaxy and offline installers); no sign-in needed." },
  { platform: "ea", note: "Installed games are detected from their install folders; no sign-in needed." },
  { platform: "ubisoft", note: "Installed games are detected locally and launched through Ubisoft Connect." },
  { platform: "battlenet", note: "Installed games are detected locally and launched through the Battle.net app." },
  { platform: "itch", note: "Installed games are read from the itch app's local library; its sign-in data is never touched." },
  { platform: "amazon", note: "Installed games are read from the Amazon Games app's local library; no sign-in needed." },
  { platform: "hoyoplay", note: "HoYoverse games (Genshin Impact, Honkai: Star Rail, Zenless Zone Zero, Honkai Impact 3rd) are read from HoYoPlay's local data; global and China editions." },
  { platform: "kuro", note: "Wuthering Waves and Punishing: Gray Raven are detected from the Kuro launcher's local files; no sign-in needed." },
  { platform: "gryphline", note: "Arknights: Endfield is detected in the launcher's game folders and opened through its own launcher, which the game requires." },
  { platform: "infold", note: "Infinity Nikki is detected from the Infold launcher's local files and opened through that launcher." },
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
          Linking an account adds games you own but haven't installed. Credentials live in the OS keychain only.
        </p>
        <Show when={store.accounts().length > 0}>
          <button class="btn" disabled={syncing()} onClick={syncNow}>
            <span classList={{ spin: syncing() }}>
              <Icon name="refresh" size={14} />
            </span>{" "}
            Sync now
          </button>
        </Show>
      </div>
      <SteamLink />
      <EpicLink />
      <section class="settings-card">
        <h4>Local detection</h4>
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
    applyTheme(next);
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
                      <Icon name="edit" size={14} />
                    </button>
                    <button class="icon-btn-flat" title="Export .theme" onClick={() => exportTheme(t.id, t.name)}>
                      <Icon name="upload" size={14} />
                    </button>
                    <Show when={!t.builtin}>
                      <button class="icon-btn-flat" title="Delete" onClick={() => remove(t.id, t.name)}>
                        <Icon name="trash" size={14} />
                      </button>
                    </Show>
                  </div>
                </div>
              )}
            </For>
          </div>
          <div class="action-row">
            <button class="btn" onClick={importTheme}>
              <Icon name="download" size={14} /> Import .theme…
            </button>
            <button class="btn" onClick={() => api.openThemesFolder().catch((e) => store.toast(String(e), "error"))}>
              <Icon name="folder" size={14} /> Open themes folder
            </button>
          </div>
          <p class="hint">Theme files edited in the themes folder reload automatically.</p>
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
        <header>
          <div>
            <h4>Playtime tracking</h4>
            <small class="muted">Record play sessions for games in the library</small>
          </div>
          <label class="toggle header-toggle">
            <input
              type="checkbox"
              checked={get("tracker:enabled", true)}
              onChange={(e) => set("tracker:enabled", e.currentTarget.checked)}
            />
            Enabled
          </label>
        </header>
        <p class="hint">
          Detects running games safely by process name and path without reading game memory (safe with Vanguard, EAC,
          BattlEye).
        </p>
        <label class="setting-row">
          <span>Idle threshold</span>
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
          Shows what you play on your Discord profile through the local Discord app. No Discord login or token is involved.
        </p>
        <Show when={get("discord:enabled", false)}>
          <ol class="steps">
            <li>
              <button class="btn" onClick={() => api.openExternal("https://discord.com/developers/applications")}>
                Open Discord Developer Portal <Icon name="external" size={13} />
              </button>
            </li>
            <li>Create a <strong>New Application</strong> and copy its <strong>Application ID</strong>:</li>
            <li>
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
            Show game name and artwork
          </label>
          <label class="toggle">
            <input
              type="checkbox"
              checked={get("discord:show_platform", true)}
              onChange={(e) => set("discord:show_platform", e.currentTarget.checked)}
            />
            Show launcher (“on Steam”)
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
            Stealth mode (share nothing)
          </label>
        </Show>
      </section>
    </div>
  );
}

// ---------------------------------------------------------------- library

function LibraryTab() {
  const [hasKey, { refetch }] = createResource(() => api.sgdbKeyPresent());
  const [key, setKey] = createSignal("");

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

  return (
    <div class="settings-stack">
      <section class="settings-card">
        <h4>Library defaults</h4>
        <p class="hint">These choices apply now and whenever the window opens. You can still change filters from the Library.</p>
        <label class="toggle">
          <input type="checkbox" checked={flag("ui:installed")} onChange={(e) => savePreference("ui:installed", e.currentTarget.checked)} />
          Show installed games only by default
        </label>
        <label class="setting-row">
          <span>Default sort</span>
          <select class="select" value={String(store.settings()["ui:sort"] ?? "recent")} onChange={(e) => savePreference("ui:sort", e.currentTarget.value)}>
            <option value="recent">Recently played</option>
            <option value="playtime">Most played</option>
            <option value="az">A–Z</option>
          </select>
        </label>
        <label class="setting-row">
          <span>Home shelf</span>
          <select class="select" value={String(store.settings()["ui:shelf"] ?? "recent")} onChange={(e) => savePreference("ui:shelf", e.currentTarget.value)}>
            <option value="recent">Recently played</option>
            <option value="queue">Play Next</option>
          </select>
        </label>
        <label class="setting-row">
          <span>All games layout</span>
          <select class="select" value={store.layoutFor("all").mode} onChange={(e) => store.setLayout({ mode: e.currentTarget.value as LayoutMode }, "all")}>
            <option value="hero">Tiles</option>
            <option value="grid">Covers</option>
            <option value="list">List</option>
          </select>
        </label>
        <label class="setting-row">
          <span>All games density</span>
          <select class="select" value={store.layoutFor("all").density} onChange={(e) => store.setLayout({ density: e.currentTarget.value as Density }, "all")}>
            <option value="compact">Compact</option>
            <option value="comfortable">Comfortable</option>
            <option value="spacious">Spacious</option>
          </select>
        </label>
      </section>
      <section class="settings-card">
        <header>
          <div>
            <h4>Automatic sync</h4>
            <small class="muted">Keep library up to date automatically</small>
          </div>
          <label class="toggle header-toggle">
            <input type="checkbox" checked={flag("library:auto_sync")} onChange={(e) => savePreference("library:auto_sync", e.currentTarget.checked)} />
            Enabled
          </label>
        </header>
        <p class="hint">
          Sync linked accounts at startup and periodically, and watch install folders. A local scan still runs at startup when this is off.
        </p>
      </section>
      <section class="settings-card">
        <header>
          <div>
            <h4>Skip store launchers</h4>
            <small class="muted">Start games directly when they allow it</small>
          </div>
          <label class="toggle header-toggle">
            <input type="checkbox" checked={flag("launch:direct")} onChange={(e) => savePreference("launch:direct", e.currentTarget.checked)} />
            Enabled
          </label>
        </header>
        <p class="hint">
          Applies to GOG, itch.io, Amazon and Epic games that run on their own. The store's cloud saves, achievements and
          overlay don't run then; change it per game under Launch options. Games that need their launcher still open it.
        </p>
      </section>
      <BackupSettings />
      <section class="settings-card">
        <h4>Artwork</h4>
        <p class="hint">
          High-res artwork is fetched automatically from Steam and local launcher files. Add a free SteamGridDB API key
          for Riot, indie, and custom entries — or browse and pick art per game from its detail menu.
        </p>
        <div class="action-row">
          <button
            class="btn"
            onClick={async () => {
              try {
                const n = await api.refreshAllArt();
                store.toast(n ? `Upgrading ${n} artwork slots in the background…` : "No artwork slots to refresh");
              } catch (e) {
                store.toast(String(e), "error");
              }
            }}
          >
            <Icon name="refresh" size={14} /> Refresh &amp; upgrade all artwork
          </button>
        </div>
        <Show
          when={!hasKey()}
          fallback={
            <div class="account-row">
              <span>SteamGridDB key saved in keychain.</span>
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
              Get a key <Icon name="external" size={13} />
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
