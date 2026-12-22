import { getCurrentWindow } from "@tauri-apps/api/window";
import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { useClock } from "../clock";
import { store } from "../store";
import type { Page } from "../types";
import { updates } from "../updates";
import { Glyph } from "./ControllerView";
import { Icon } from "./Icon";
import { Logo } from "./Logo";

const PAGES: { id: Page; label: string }[] = [
  { id: "home", label: "Home" },
  { id: "library", label: "Library" },
  { id: "activity", label: "Activity" },
  { id: "storage", label: "Storage" },
  { id: "store", label: "Store" },
];

const timeFmt = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });

/** In Big Picture, "Home" is its spotlight screen rather than the desktop Home page. */
function go(p: Page) {
  if (store.tv() && p === "home") {
    (document.activeElement as HTMLElement | null)?.blur?.();
    store.setTvHome(true);
    return;
  }
  store.setTvHome(false);
  store.navigate(p);
}

function stepPage(delta: number) {
  const cur: Page = store.tv() && store.tvHome() ? "home" : store.page();
  const idx = PAGES.findIndex((p) => p.id === cur);
  const next = PAGES[(idx + delta + PAGES.length) % PAGES.length].id;
  go(next);
}

/** Custom title bar: brand, page navigation, quick actions and window controls. */
export function TopBar() {
  const win = getCurrentWindow();
  const now = useClock();
  const [maximized, setMaximized] = createSignal(false);

  onMount(() => {
    void win.isMaximized().then(setMaximized);
    const un = win.onResized(() => void win.isMaximized().then(setMaximized));
    onCleanup(() => void un.then((f) => f()));
  });

  return (
    <header class="topbar" classList={{ "topbar-tv": store.tv() }} data-tauri-drag-region>
      <button class="brand" title="Home" onClick={() => go("home")}>
        <Logo size={24} />
        <span class="brand-word" aria-label="Uni Launcher">
          UNI<span class="brand-accent">LAUNCHER</span>
        </span>
      </button>

      <nav class="pill-nav" aria-label="Pages">
        <Show when={store.tv()}>
          <button class="bp-bumper" onClick={() => stepPage(-1)} title="Previous page">
            <Glyph family={store.bpFamily()} action="prevTab" />
          </button>
        </Show>
        <For each={PAGES}>
          {(p) => (
            <button
              classList={{
                active: store.tv()
                  ? (store.tvHome() ? p.id === "home" : store.page() === p.id)
                  : store.page() === p.id,
              }}
              aria-current={store.page() === p.id ? "page" : undefined}
              onClick={() => go(p.id)}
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
        <Show when={store.tv()}>
          <button class="bp-bumper" onClick={() => stepPage(1)} title="Next page">
            <Glyph family={store.bpFamily()} action="nextTab" />
          </button>
        </Show>
      </nav>

      <div class="topbar-actions">
        <Show
          when={!store.tv()}
          fallback={
            <div class="bp-status">
              <button
                class="bp-device bp-device-themed"
                classList={{ connected: store.bpDevice().connected }}
                title="Click to switch controller button prompts (Auto / Xbox / PlayStation / Nintendo / Steam Deck)"
                onClick={() => store.cycleBpOverride()}
              >
                <Icon name="controller" size={16} />
                <span>{store.bpDeviceLabel()}</span>
              </button>
              <span class="bp-clock bp-clock-themed">{timeFmt.format(now())}</span>
              <button class="bp-exit-btn bp-exit-btn-themed" title="Settings" onClick={() => store.setSettingsOpen("controller")}>
                <Icon name="settings" size={16} />
              </button>
              <button class="bp-exit-btn bp-exit-btn-themed" title="Exit Big Picture" onClick={() => store.setTv(false)}>
                <Icon name="close" size={16} />
              </button>
            </div>
          }
        >
          <button class="bar-btn" title="Quick launch" onClick={() => store.setQuick(true)}>
            <Icon name="search" size={16} />
          </button>
          <button class="bar-btn" title="Big Picture mode" onClick={() => store.setTv(true)}>
            <Icon name="controller" size={18} />
          </button>
          <Show when={updates.available()}>
            {(u) => (
              <button class="update-pill" title={`Uni Launcher ${u().version} is available`} onClick={() => updates.setDialogOpen(true)}>
                <Icon name="download" size={13} /> Update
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
              <Icon name="refresh" size={16} />
            </span>
          </button>
          <button class="bar-btn" title="Accounts" onClick={() => store.setSettingsOpen("accounts")}>
            <Icon name="user" size={16} />
          </button>
          <button class="bar-btn" title="Settings" onClick={() => store.setSettingsOpen("general")}>
            <Icon name="settings" size={16} />
          </button>
          <span class="bar-sep" />
          <button class="bar-btn win-btn" title="Minimize" onClick={() => void win.minimize()}>
            <Icon name="minimize" size={15} />
          </button>
          <button
            class="bar-btn win-btn"
            title={maximized() ? "Restore" : "Maximize"}
            onClick={() => void win.toggleMaximize()}
          >
            <Icon name={maximized() ? "restore" : "maximize"} size={13} />
          </button>
          <button class="bar-btn win-btn win-close" title="Close" onClick={() => void win.close()}>
            <Icon name="close" size={15} />
          </button>
        </Show>
      </div>
    </header>
  );
}
