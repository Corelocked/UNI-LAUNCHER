import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { Portal } from "solid-js/web";
import { api, artUrl } from "../api";
import { useClock } from "../clock";
import { pendingAsk } from "../dialogs";
import { duration, elapsed, placeholderArt, relativeTime } from "../format";
import {
  type ControllerFamily,
  type GamepadAction,
  detectController,
  glyphFor,
  isDirectional,
  pulseHaptic,
  readGamepadAction,
} from "../gamepad";
import { PLATFORMS } from "../platforms";
import * as spatial from "../spatial";
import { store } from "../store";
import type { GameView, Page } from "../types";
import { launchLabel } from "./DetailPanel";
import { Art, TileArt } from "./GameCard";
import { Icon } from "./Icon";
import { Logo } from "./Logo";
import { PlatformBadge } from "./PlatformBadge";
import {
  TvOverlays,
  keyboardOpen,
  openKeyboard,
  openPicker,
  overlayAction,
  pickerOpen,
} from "./TvOverlays";

type BpTab = "recent" | "favorites" | "queue" | "all";
type Section = "spotlight" | Exclude<Page, "home">;

/** Big Picture sections, switched with the bumpers. The spotlight is Big Picture's own home. */
const SECTIONS: { id: Section; label: string }[] = [
  { id: "spotlight", label: "Home" },
  { id: "library", label: "Library" },
  { id: "activity", label: "Activity" },
  { id: "storage", label: "Storage" },
  { id: "store", label: "Store" },
];

const timeFmt = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });

/** Text is sized for a desk; on a TV-sized screen scale the whole UI up. */
function tvZoom(): number {
  const w = Math.max(window.screen.width, window.innerWidth);
  return Math.round(Math.min(1.75, Math.max(1, w / 1500)) * 100) / 100;
}

export type GlyphAction = Exclude<GamepadAction, "up" | "down" | "left" | "right">;

/** Adaptive button glyph chip styled authentically for the active controller family. */
export function Glyph(props: { family: ControllerFamily; action: GlyphAction }) {
  const info = () => glyphFor(props.family, props.action);
  return (
    <span class={`bp-glyph bp-glyph-${props.family} bp-glyph-${info().shape} bp-tone-${info().tone}`} aria-hidden="true">
      {info().label}
    </span>
  );
}

export function ControllerView() {
  const win = getCurrentWindow();
  const webview = getCurrentWebview();
  const now = useClock();

  const [tab, setTab] = createSignal<BpTab>("recent");
  const [selected, setSelected] = createSignal<number | null>(store.selectedId());
  const [choice, setChoice] = createSignal(0);
  const [busy, setBusy] = createSignal(false);
  const [logoFailed, setLogoFailed] = createSignal(false);
  const device = store.bpDevice;
  const setDevice = store.setBpDevice;
  /** Re-evaluated on every focus change, for the context-sensitive hints. */
  const [focusKind, setFocusKind] = createSignal<"text" | "select" | "other">("other");
  const [modal, setModal] = createSignal(false);

  const effectiveFamily = store.bpFamily;
  const spotlight = () => store.tvHome() && !modal();

  const section = createMemo<Section>(() => {
    if (store.tvHome()) return "spotlight";
    const p = store.page();
    return p === "home" ? "library" : p;
  });

  const installed = createMemo(() => store.games().filter((g) => !g.hidden && g.installed));
  const hasFavorites = createMemo(() => installed().some((g) => g.favorite));
  const hasQueue = createMemo(() => store.queue().some((g) => g.installed));

  const tabs = createMemo<{ id: BpTab; label: string }[]>(() => [
    { id: "recent", label: "Recent" },
    ...(hasFavorites() ? [{ id: "favorites" as const, label: "Favorites" }] : []),
    ...(hasQueue() ? [{ id: "queue" as const, label: "Play Next" }] : []),
    { id: "all", label: "All Games" },
  ]);

  const games = createMemo<GameView[]>(() => {
    const list = installed();
    switch (tab()) {
      case "favorites":
        return list
          .filter((g) => g.favorite)
          .sort((a, b) => (b.last_played ?? 0) - (a.last_played ?? 0) || a.sort_title.localeCompare(b.sort_title));
      case "queue":
        return store.queue().filter((g) => g.installed);
      case "all":
        return [...list].sort((a, b) => a.sort_title.localeCompare(b.sort_title));
      default:
        return [...list].sort(
          (a, b) => (b.last_played ?? 0) - (a.last_played ?? 0) || a.sort_title.localeCompare(b.sort_title),
        );
    }
  });

  // If the current tab disappears (e.g., last favorite unfavorited), fall back to Recent.
  createEffect(() => {
    if (!tabs().some((t) => t.id === tab())) setTab("recent");
  });

  const current = createMemo(() => games().find((g) => g.id === selected()) ?? games()[0] ?? null);
  const currentIndex = createMemo(() => {
    const g = current();
    return g ? games().findIndex((x) => x.id === g.id) : -1;
  });
  const copies = createMemo(() => current()?.sources.filter((s) => s.installed) ?? []);
  const source = createMemo(() => copies()[choice()] ?? copies()[0] ?? null);
  const liveSession = createMemo(() => {
    const g = current();
    return g ? store.playing().get(g.id) ?? null : null;
  });

  createEffect(
    on(
      () => [current()?.id, current()?.logo?.path, current()?.logo?.version] as const,
      () => setLogoFailed(false),
    ),
  );

  let rail: HTMLDivElement | undefined;
  let launched: number | undefined;
  let detected = false;
  /** The library card that opened the detail panel, to return to on Back. */
  let openedFrom: HTMLElement | null = null;
  const report = (e: unknown) => store.toast(String(e), "error");

  // Bring the window back once a game launched from Big Picture exits.
  createEffect(() => {
    const live = store.live();
    if (launched == null) return;
    if (live.some((session) => session.source_id === launched)) detected = true;
    else if (detected) {
      launched = undefined;
      detected = false;
      void win.unminimize().then(() => win.setFocus()).catch(report);
    }
  });

  createEffect(() => {
    if (!spotlight()) return;
    current();
    requestAnimationFrame(() => {
      rail?.querySelector<HTMLElement>(".bp-tile.chosen")?.scrollIntoView({
        inline: "center",
        block: "nearest",
        behavior: "smooth",
      });
    });
  });

  // The page behind the footer must not run under it.
  createEffect(() => document.documentElement.classList.toggle("tv-paged", !store.tvHome()));

  // A launch can raise a save conflict (or another dialog): put the controller focus inside it.
  createEffect(
    on(
      () => [store.conflict(), pendingAsk.request()] as const,
      ([c, a]) => {
        if (c || a) requestAnimationFrame(() => spatial.focusFirst(".btn-primary"));
      },
    ),
  );

  function select(id: number) {
    setSelected(id);
    setChoice(0);
  }

  function switchTab(delta: number) {
    const list = tabs();
    if (list.length <= 1) return;
    const idx = list.findIndex((t) => t.id === tab());
    const next = list[(idx + delta + list.length) % list.length];
    setTab(next.id);
    setChoice(0);
  }

  /** Focus the first useful control once a page has rendered. */
  function focusPage(preferred?: string, fresh = false) {
    requestAnimationFrame(() => requestAnimationFrame(() => spatial.focusFirst(preferred, fresh)));
  }

  function goSection(id: Section) {
    if (id === "spotlight") {
      (document.activeElement as HTMLElement | null)?.blur?.();
      store.setTvHome(true);
      return;
    }
    store.setTvHome(false);
    store.navigate(id);
    focusPage(undefined, true);
  }

  function switchSection(delta: number) {
    const idx = SECTIONS.findIndex((s) => s.id === section());
    goSection(SECTIONS[(idx + delta + SECTIONS.length) % SECTIONS.length].id);
  }

  /** The full Library detail page of a game: every per-game action lives there. */
  function openDetails(g: GameView | null) {
    if (!g) return;
    store.setSelectedId(g.id);
    store.setTvHome(false);
    store.navigate("library");
    openedFrom = null;
    focusPage(".detail-foot .play-btn");
  }

  const cycleGlyphOverride = store.cycleBpOverride;

  async function toggleFavorite() {
    const g = current();
    if (!g) return;
    await store.act(() => api.setFavorite(g.id, !g.favorite));
  }

  async function play() {
    const g = current();
    const copy = source();
    if (!g || !copy || busy() || store.conflict() || store.playing().has(g.id)) return;
    setBusy(true);
    setSelected(g.id);
    launched = copy.id;
    detected = false;
    if (store.settings()["ui:haptics"] !== false) pulseHaptic();
    try {
      await store.launch(copy.id);
    } finally {
      setBusy(false);
    }
  }

  /** Controller input on Big Picture's own spotlight home. */
  function spotlightAction(action: GamepadAction) {
    switch (action) {
      case "back":
        store.setTv(false);
        return;
      case "prevTab":
        return switchSection(-1);
      case "nextTab":
        return switchSection(1);
      case "up":
        return switchTab(-1);
      case "down":
        return switchTab(1);
    }

    const list = games();
    const g = current();
    if (!g || !list.length) {
      if (action === "confirm") goSection("library");
      return;
    }

    if (action === "confirm") void play();
    else if (action === "favorite") void toggleFavorite();
    else if (action === "menu") openDetails(g);
    else if (action === "secondary") {
      if (copies().length > 1) setChoice((i) => (i + 1) % copies().length);
    } else if (action === "left" || action === "right" || action === "pagePrev" || action === "pageNext") {
      const delta = action === "left" ? -1 : action === "right" ? 1 : action === "pagePrev" ? -4 : 4;
      const idx = Math.max(0, Math.min(list.length - 1, currentIndex() + delta));
      if (list[idx]) select(list[idx].id);
    }
  }

  /** Controller input on regular app pages and dialogs. */
  function pageAction(action: GamepadAction) {
    const inModal = spatial.modalOpen();
    switch (action) {
      case "up":
      case "down":
      case "left":
      case "right":
        spatial.move(action);
        return;
      case "confirm": {
        const hit = spatial.activate();
        if (hit?.kind === "text") openKeyboard(hit.el);
        else if (hit?.kind === "select") openPicker(hit.el);
        else if (hit?.kind === "clicked" && hit.el.closest(".library-grid")) {
          // Selecting a game opens its detail panel: continue there.
          openedFrom = hit.el;
          focusPage(".detail-foot .play-btn");
        }
        return;
      }
      case "back":
        if (spatial.back()) return;
        if (section() === "library" && store.selectedId() != null) {
          store.setSelectedId(null);
          const card = openedFrom;
          openedFrom = null;
          if (card?.isConnected) requestAnimationFrame(() => spatial.focus(card, "center"));
          else focusPage();
          return;
        }
        goSection("spotlight");
        return;
      case "prevTab":
      case "nextTab": {
        const d = action === "prevTab" ? -1 : 1;
        if (!inModal) switchSection(d);
        else spatial.cycleModalTabs(d);
        return;
      }
      case "pagePrev":
        spatial.page(-1);
        return;
      case "pageNext":
        spatial.page(1);
        return;
      case "menu":
        if (!inModal) goSection("spotlight");
        return;
    }
  }

  function exitBigPicture() {
    if (store.settings()["ui:haptics"] !== false) pulseHaptic(22, 0.18, 0.08);
    store.setSettingsOpen(null);
    store.setTv(false);
  }

  function handleAction(action: GamepadAction) {
    if (overlayAction(action)) return;
    if (action === "exit") {
      exitBigPicture();
      return;
    }
    setModal(spatial.modalOpen());
    if (spotlight()) spotlightAction(action);
    else pageAction(action);
  }

  onMount(() => {
    const zoom = tvZoom();
    let wasMaximized = false;
    void (async () => {
      try {
        wasMaximized = await win.isMaximized();
        if (!wasMaximized) {
          await win.maximize().catch(() => win.toggleMaximize());
        }
        await webview.setZoom(zoom);
      } catch (e) {
        report(e);
      }
    })();
    const untrack = spatial.installFocusTracking();

    // Inspect already-connected gamepads immediately on entry.
    const refreshConnected = () => {
      const pads = navigator.getGamepads?.() ?? [];
      const first = pads.find((p): p is Gamepad => !!p?.connected);
      if (first) {
        const info = detectController(first.id);
        setDevice({ family: info.family, name: info.name, connected: true });
      } else {
        setDevice({ family: "keyboard", name: "Keyboard", connected: false });
      }
    };
    refreshConnected();

    const onConnected = (e: GamepadEvent) => {
      const info = detectController(e.gamepad.id);
      setDevice({ family: info.family, name: info.name, connected: true });
      store.toast(`Connected: ${info.name}`, "info");
    };
    const onDisconnected = () => refreshConnected();
    window.addEventListener("gamepadconnected", onConnected);
    window.addEventListener("gamepaddisconnected", onDisconnected);

    const onFocus = () => {
      const el = document.activeElement;
      setFocusKind(spatial.isTextField(el) ? "text" : el instanceof HTMLSelectElement ? "select" : "other");
      setModal(spatial.modalOpen());
    };
    document.addEventListener("focusin", onFocus);
    // Dialogs opened by mouse or by the app itself change which hints apply.
    const modalWatch = new MutationObserver(() => setModal(spatial.modalOpen()));
    modalWatch.observe(document.body, { childList: true, subtree: true });

    const SPOTLIGHT_KEYS: Record<string, GamepadAction> = {
      ArrowLeft: "left",
      ArrowRight: "right",
      ArrowUp: "up",
      ArrowDown: "down",
      Enter: "confirm",
      " ": "confirm",
      Escape: "back",
      Backspace: "back",
      x: "secondary",
      X: "secondary",
      f: "favorite",
      F: "favorite",
      i: "menu",
      I: "menu",
      q: "prevTab",
      Q: "prevTab",
      e: "nextTab",
      E: "nextTab",
      PageUp: "pagePrev",
      PageDown: "pageNext",
    };
    const PAGE_KEYS: Record<string, GamepadAction> = {
      ArrowLeft: "left",
      ArrowRight: "right",
      ArrowUp: "up",
      ArrowDown: "down",
      Escape: "back",
    };

    const onKeyboard = (e: KeyboardEvent) => {
      // Typing on a real keyboard goes straight into the focused field.
      if (keyboardOpen()) {
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopImmediatePropagation();
          overlayAction("back");
        }
        return;
      }
      let action: GamepadAction | undefined;
      if (pickerOpen()) {
        action = { ...PAGE_KEYS, Enter: "confirm", " ": "confirm" }[e.key] as GamepadAction | undefined;
      } else if (spotlight() && !spatial.modalOpen()) {
        action = SPOTLIGHT_KEYS[e.key];
      } else {
        const t = e.target;
        // Leave keys alone in text fields; elsewhere arrows navigate and Escape backs out.
        if (!spatial.isTextField(t)) action = PAGE_KEYS[e.key];
        // Up/Down mean nothing in a one-line field, so they leave it (Left/Right still move the caret).
        else if (t instanceof HTMLInputElement && (e.key === "ArrowUp" || e.key === "ArrowDown")) action = PAGE_KEYS[e.key];
        // A dropdown opens the same picker a controller gets (arrows would otherwise trap focus in it).
        if (t instanceof HTMLSelectElement && (e.key === "Enter" || e.key === " ")) action = "confirm";
        if (t instanceof HTMLInputElement && t.type === "range" && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
          action = undefined;
        }
      }
      if (!action) return;
      e.stopImmediatePropagation();
      e.preventDefault();
      if (device().family !== "keyboard") {
        setDevice((d) => ({ ...d, family: "keyboard", name: "Keyboard" }));
      }
      if (!e.repeat || isDirectional(action)) handleAction(action);
    };
    window.addEventListener("keydown", onKeyboard, true);

    // Multi-controller polling loop: listens to EVERY connected gamepad simultaneously
    // and automatically adapts prompts to whichever controller was touched last.
    let lastAction: GamepadAction | null = null;
    let nextRepeat = 0;
    let frame = 0;

    function poll(ts: number) {
      let activeAction: GamepadAction | null = null;
      if (document.hasFocus()) {
        const pads = navigator.getGamepads?.() ?? [];
        for (const pad of pads) {
          if (!pad?.connected) continue;
          const info = detectController(pad.id);
          const act = readGamepadAction(pad, info.family);
          if (act) {
            if (device().family !== info.family || device().name !== info.name || !device().connected) {
              setDevice({ family: info.family, name: info.name, connected: true });
            }
            activeAction = act;
            break;
          }
        }
      }

      if (activeAction && (activeAction !== lastAction || (isDirectional(activeAction) && ts >= nextRepeat))) {
        handleAction(activeAction);
        const speed = store.settings()["ui:repeat"];
        const interval = speed === "slow" ? 200 : speed === "fast" ? 85 : 125;
        nextRepeat = ts + (activeAction === lastAction ? interval : 340);
      }
      lastAction = activeAction;
      frame = requestAnimationFrame(poll);
    }
    frame = requestAnimationFrame(poll);

    onCleanup(() => {
      cancelAnimationFrame(frame);
      untrack();
      modalWatch.disconnect();
      document.removeEventListener("focusin", onFocus);
      window.removeEventListener("keydown", onKeyboard, true);
      window.removeEventListener("gamepadconnected", onConnected);
      window.removeEventListener("gamepaddisconnected", onDisconnected);
      document.documentElement.classList.remove("tv-paged");
      // Re-align the desktop Home/Library scroller, which Big Picture collapsed to Library only.
      store.navigate(store.page());
      void (async () => {
        try {
          await webview.setZoom(1);
          if (!wasMaximized && (await win.isMaximized())) {
            await win.unmaximize().catch(() => win.toggleMaximize());
          }
        } catch (e) {
          report(e);
        }
      })();
    });
  });

  const backdropSrc = createMemo(() => {
    const g = current();
    return artUrl(g?.hero ?? g?.cover);
  });

  const deviceLabel = store.bpDeviceLabel;

  const fam = effectiveFamily;

  return (
    <>
      <TvOverlays />
      <Show
        when={store.tvHome()}
        fallback={
          // Portaled so the prompts stay visible above dialogs and the keyboard.
          <Portal>
          <footer class="bp-hints bp-hints-paged" data-sn-skip>
            <Show
              when={keyboardOpen()}
              fallback={
                <Show
                  when={pickerOpen()}
                  fallback={
                    <>
                      <span class="bp-hint static">
                        <Glyph family={fam()} action="confirm" />
                        <span>{focusKind() === "text" ? "Type" : focusKind() === "select" ? "Choose" : "Select"}</span>
                      </span>
                      <button class="bp-hint" onClick={() => pageAction("back")}>
                        <Glyph family={fam()} action="back" />
                        <span>Back</span>
                      </button>
                      <button class="bp-hint" onClick={() => pageAction("nextTab")}>
                        <Glyph family={fam()} action="prevTab" />
                        <Glyph family={fam()} action="nextTab" />
                        <span>{modal() ? "Switch tab" : "Switch page"}</span>
                      </button>
                      <span class="bp-hint static">
                        <Glyph family={fam()} action="pagePrev" />
                        <Glyph family={fam()} action="pageNext" />
                        <span>Scroll</span>
                      </span>
                      <button class="bp-hint bp-hint-end" onClick={() => exitBigPicture()}>
                        <Glyph family={fam()} action="exit" />
                        <span>Exit Big Picture</span>
                      </button>
                    </>
                  }
                >
                  <span class="bp-hint static">
                    <Glyph family={fam()} action="confirm" />
                    <span>Choose</span>
                  </span>
                  <span class="bp-hint static">
                    <Glyph family={fam()} action="back" />
                    <span>Cancel</span>
                  </span>
                </Show>
              }
            >
              <span class="bp-hint static">
                <Glyph family={fam()} action="confirm" />
                <span>Type key</span>
              </span>
              <span class="bp-hint static">
                <Glyph family={fam()} action="secondary" />
                <span>Delete</span>
              </span>
              <span class="bp-hint static">
                <Glyph family={fam()} action="favorite" />
                <span>Space</span>
              </span>
              <span class="bp-hint static">
                <Glyph family={fam()} action="prevTab" />
                <span>Caps</span>
              </span>
              <span class="bp-hint static">
                <Glyph family={fam()} action="nextTab" />
                <span>Symbols</span>
              </span>
              <span class="bp-hint static">
                <Glyph family={fam()} action="menu" />
                <span>Done</span>
              </span>
              <button class="bp-hint bp-hint-end" onClick={() => overlayAction("back")}>
                <Glyph family={fam()} action="back" />
                <span>Close</span>
              </button>
            </Show>
          </footer>
          </Portal>
        }
      >
        <div class="bp" role="application" aria-label="Big Picture Mode" data-sn-skip>
          <Show when={backdropSrc()} keyed>
            {(src) => (
              <div class="bp-backdrop" aria-hidden="true">
                <Art src={src} title="" />
              </div>
            )}
          </Show>
          <div class="bp-scrim" aria-hidden="true" />

          {/* Top bar: unified 3-column bar matching desktop & Big Picture sub-pages */}
          <header class="bp-top">
            <button class="brand" title="Big Picture Home" onClick={() => goSection("spotlight")}>
              <Logo size={24} />
              <span class="brand-word" aria-label="Uni Launcher">
                UNI<span class="brand-accent">LAUNCHER</span>
              </span>
            </button>

            <nav class="bp-tabs" role="tablist" aria-label="Big Picture sections">
              <button class="bp-bumper" onClick={() => switchSection(-1)} title="Previous section">
                <Glyph family={fam()} action="prevTab" />
              </button>
              <For each={SECTIONS}>
                {(s) => (
                  <button
                    role="tab"
                    class="bp-tab"
                    aria-selected={section() === s.id}
                    classList={{ active: section() === s.id }}
                    onClick={() => goSection(s.id)}
                  >
                    {s.label}
                    <Show when={s.id === "store" && store.freeNow().length > 0}>
                      <span class="nav-badge">{store.freeNow().length}</span>
                    </Show>
                    <Show when={s.id === "activity" && store.live().length > 0}>
                      <span class="live-dot" />
                    </Show>
                  </button>
                )}
              </For>
              <button class="bp-bumper" onClick={() => switchSection(1)} title="Next section">
                <Glyph family={fam()} action="nextTab" />
              </button>
            </nav>

            <div class="bp-status">
              <button
                class="bp-device"
                classList={{ connected: device().connected }}
                title="Click to switch controller button prompts (Auto / Xbox / PlayStation / Nintendo / Steam Deck)"
                onClick={cycleGlyphOverride}
              >
                <Icon name="controller" size={16} />
                <span>{deviceLabel()}</span>
              </button>
              <span class="bp-clock">{timeFmt.format(now())}</span>
              <button class="bp-exit-btn" title="Settings" onClick={() => store.setSettingsOpen("controller")}>
                <Icon name="settings" size={16} />
              </button>
              <button class="bp-exit-btn" title="Exit Big Picture" onClick={() => store.setTv(false)}>
                <Icon name="close" size={16} />
              </button>
            </div>
          </header>

          {/* Main Spotlight Stage */}
          <div class="bp-stage">
            <Show
              when={current()}
              fallback={
                <div class="bp-hero">
                  <h1 class="bp-title">No installed games</h1>
                  <p class="bp-meta">Browse your whole library to install something, or add a game.</p>
                  <div class="bp-actions">
                    <button class="bp-play-cta" onClick={() => goSection("library")}>
                      <Glyph family={fam()} action="confirm" /> Open Library
                    </button>
                  </div>
                </div>
              }
            >
              {(g) => {
                const showLogo = () => !!g().logo && !logoFailed();
                const isPlaying = () => !!liveSession();
                return (
                  <div class="bp-hero">
                    <Show when={showLogo()} fallback={<h1 class="bp-title">{g().title}</h1>}>
                      <div class="bp-logo">
                        <Art src={artUrl(g().logo)} title={g().title} fit="contain" onError={() => setLogoFailed(true)} />
                      </div>
                      <h1 class="sr-only">{g().title}</h1>
                    </Show>

                    <div class="bp-meta">
                      <Show when={liveSession()}>
                        {(l) => (
                          <span class="home-live-pill">
                            <span class="live-dot" /> Playing · {elapsed(l().started_at, now())}
                          </span>
                        )}
                      </Show>
                      <Show when={source()}>
                        {(s) => (
                          <>
                            <PlatformBadge platform={s().platform} size="sm" />
                            <span>{PLATFORMS[s().platform].name}</span>
                          </>
                        )}
                      </Show>
                      <Show when={g().playtime_secs}>
                        <span class="home-meta-dot" aria-hidden="true" />
                        <span>{duration(g().playtime_secs)}</span>
                      </Show>
                      <Show when={!isPlaying() && g().last_played}>
                        <span class="home-meta-dot" aria-hidden="true" />
                        <span>Played {relativeTime(g().last_played)}</span>
                      </Show>
                    </div>

                    <div class="bp-actions">
                      <Show when={source()}>
                        {(s) => {
                          const label = () => {
                            if (isPlaying()) return "Playing now";
                            if (busy()) return "Launching…";
                            return launchLabel(s());
                          };
                          return (
                            <button class="bp-play-cta" disabled={busy() || isPlaying()} onClick={() => void play()}>
                              <Glyph family={fam()} action="confirm" />
                              <span>{label()}</span>
                            </button>
                          );
                        }}
                      </Show>

                      <button
                        class="btn-glass bp-sec-btn"
                        classList={{ fav: g().favorite }}
                        onClick={() => void toggleFavorite()}
                      >
                        <Glyph family={fam()} action="favorite" />
                        <Icon name="star" size={15} solid={g().favorite} />
                        <span>{g().favorite ? "Favorited" : "Favorite"}</span>
                      </button>

                      <Show when={copies().length > 1}>
                        <button class="btn-glass bp-sec-btn" onClick={() => spotlightAction("secondary")}>
                          <Glyph family={fam()} action="secondary" />
                          <span>
                            Copy {choice() + 1}/{copies().length}
                          </span>
                        </button>
                      </Show>

                      <button class="btn-glass bp-sec-btn" onClick={() => openDetails(g())}>
                        <Glyph family={fam()} action="menu" />
                        <span>Details &amp; options</span>
                      </button>
                    </div>
                  </div>
                );
              }}
            </Show>

            {/* Horizontal 16:9 Spotlight Carousel */}
            <Show when={games().length > 0}>
              <div class="bp-carousel-wrap">
                <div class="bp-carousel-head">
                  <div class="bp-cats" role="tablist" aria-label="Game lists">
                    <For each={tabs()}>
                      {(t) => (
                        <button
                          role="tab"
                          class="bp-cat"
                          aria-selected={tab() === t.id}
                          classList={{ active: tab() === t.id }}
                          onClick={() => {
                            setTab(t.id);
                            setChoice(0);
                          }}
                        >
                          {t.label}
                        </button>
                      )}
                    </For>
                    <span class="bp-cats-hint" aria-hidden="true">
                      <span class="bp-glyph bp-glyph-key">↑</span>
                      <span class="bp-glyph bp-glyph-key">↓</span>
                    </span>
                  </div>
                  <span class="home-shelf-label">
                    {currentIndex() + 1} / {games().length}
                  </span>
                </div>
                <div class="bp-rail" ref={rail}>
                  <For each={games()}>
                    {(g) => {
                      const chosen = () => current()?.id === g.id;
                      const playing = () => store.playing().has(g.id);
                      return (
                        <button
                          class="bp-tile"
                          classList={{ chosen: chosen() }}
                          onClick={() => select(g.id)}
                          onDblClick={() => {
                            select(g.id);
                            void play();
                          }}
                        >
                          <div class="bp-tile-art" style={{ background: placeholderArt(g.title) }}>
                            <TileArt game={g} />
                            <div class="tile-shade" />
                            <div class="card-badges">
                              <PlatformBadge platform={g.sources[0]?.platform ?? "manual"} size="sm" />
                            </div>
                            <Show when={playing() || g.favorite}>
                              <div class="card-status-row">
                                <Show when={playing()}>
                                  <span class="card-live">
                                    <span class="live-dot" /> Playing
                                  </span>
                                </Show>
                                <Show when={g.favorite}>
                                  <span class="card-fav">
                                    <Icon name="star" size={12} solid />
                                  </span>
                                </Show>
                              </div>
                            </Show>
                            <div class="tile-text">
                              <span class="tile-title">{g.title}</span>
                            </div>
                          </div>
                        </button>
                      );
                    }}
                  </For>
                </div>
              </div>
            </Show>
          </div>

          {/* Adaptive controller prompt footer */}
          <footer class="bp-hints">
            <button class="bp-hint" onClick={() => void play()}>
              <Glyph family={fam()} action="confirm" />
              <span>Play</span>
            </button>
            <button class="bp-hint" onClick={() => openDetails(current())}>
              <Glyph family={fam()} action="menu" />
              <span>Details</span>
            </button>
            <button class="bp-hint" onClick={() => void toggleFavorite()}>
              <Glyph family={fam()} action="favorite" />
              <span>Favorite</span>
            </button>
            <Show when={copies().length > 1}>
              <button class="bp-hint" onClick={() => spotlightAction("secondary")}>
                <Glyph family={fam()} action="secondary" />
                <span>Switch copy</span>
              </button>
            </Show>
            <button class="bp-hint" onClick={() => switchSection(1)}>
              <Glyph family={fam()} action="prevTab" />
              <Glyph family={fam()} action="nextTab" />
              <span>Library, Store & more</span>
            </button>
            <button class="bp-hint bp-hint-end" onClick={() => store.setTv(false)}>
              <Glyph family={fam()} action="back" />
              <span>Exit</span>
            </button>
          </footer>
        </div>
      </Show>
    </>
  );
}
