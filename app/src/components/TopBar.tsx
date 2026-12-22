import { getCurrentWindow } from "@tauri-apps/api/window";
import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { store } from "../store";
import { updates } from "../updates";
import type { Page } from "../types";
import { Icon } from "./Icon";
import { Logo } from "./Logo";

const PAGES: { id: Page; label: string }[] = [
  { id: "home", label: "Home" },
  { id: "library", label: "Library" },
  { id: "activity", label: "Activity" },
  { id: "store", label: "Store" },
];

/** Custom title bar: brand, page navigation, quick actions and window controls. */
export function TopBar() {
  const win = getCurrentWindow();
  const [maximized, setMaximized] = createSignal(false);

  onMount(() => {
    void win.isMaximized().then(setMaximized);
    const un = win.onResized(() => void win.isMaximized().then(setMaximized));
    onCleanup(() => void un.then((f) => f()));
  });

  return (
    <header class="topbar" data-tauri-drag-region>
      <button class="brand" title="Home" onClick={() => store.navigate("home")}>
        <Logo size={28} />
        <span class="brand-word" aria-label="Uni Launcher">
          UNI<span class="brand-accent">LAUNCHER</span>
        </span>
      </button>

      <nav class="pill-nav" aria-label="Pages">
        <For each={PAGES}>
          {(p) => (
            <button
              classList={{ active: store.page() === p.id }}
              aria-current={store.page() === p.id ? "page" : undefined}
              onClick={() => store.navigate(p.id)}
            >
              {p.label}
              <Show when={p.id === "store" && store.freeNow().length > 0}>
                <span class="nav-badge" title={`Free right now: ${store.freeNow().map((i) => i.title).join(", ")}`}>
                  {store.freeNow().length}
                </span>
              </Show>
              <Show when={p.id === "activity" && store.live().length > 0}>
                <span class="live-dot" title={`Playing ${store.live().map((l) => l.title).join(", ")}`} />
              </Show>
            </button>
          )}
        </For>
      </nav>

      <div class="topbar-actions">
        <Show when={updates.available()}>
          {(u) => (
            <button class="update-pill" title={`Uni Launcher ${u().version} is available`} onClick={() => updates.setDialogOpen(true)}>
              <Icon name="refresh" size={14} /> Update
            </button>
          )}
        </Show>
        <button
          class="bar-btn"
          title={store.scanning() ? "Scanning…" : "Rescan launchers and sync accounts"}
          disabled={store.scanning()}
          onClick={() => store.rescan()}
        >
          <span classList={{ spin: store.scanning() }}>
            <Icon name="refresh" />
          </span>
        </button>
        <button class="bar-btn" title="Accounts" onClick={() => store.setSettingsOpen("accounts")}>
          <Icon name="user" />
        </button>
        <button class="bar-btn" title="Settings" onClick={() => store.setSettingsOpen("appearance")}>
          <Icon name="settings" />
        </button>
        <span class="bar-sep" />
        <button class="bar-btn win-btn" title="Minimize" onClick={() => void win.minimize()}>
          <Icon name="minimize" size={16} />
        </button>
        <button
          class="bar-btn win-btn"
          title={maximized() ? "Restore" : "Maximize"}
          onClick={() => void win.toggleMaximize()}
        >
          <Icon name={maximized() ? "restore" : "maximize"} size={14} />
        </button>
        <button class="bar-btn win-btn win-close" title="Close" onClick={() => void win.close()}>
          <Icon name="close" size={16} />
        </button>
      </div>
    </header>
  );
}
