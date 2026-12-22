import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { api, artUrl } from "../api";
import { placeholderArt, relativeTime } from "../format";
import { store } from "../store";
import type { DiscoverPrice, DiscoverQuery, DiscoverSort, Recommendations, StoreItem, StorePrice } from "../types";
import { Art } from "./GameCard";
import { Icon } from "./Icon";
import { RegionSelect, StoreToggles, setStorePreference } from "./StorePreferences";
import { PlatformBadge } from "./PlatformBadge";

const STORE_NAME = { steam: "Steam", epic: "Epic Games Store" } as const;
const SHORT_NAME = { steam: "Steam", epic: "Epic" } as const;

const dateFmt = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });

function money(cents: number, currency: string): string {
  try {
    return new Intl.NumberFormat(undefined, { style: "currency", currency }).format(cents / 100);
  } catch {
    return `${(cents / 100).toFixed(2)} ${currency}`;
  }
}

/** "2 days left", "5 h left", "40 min left". */
function timeLeft(until: number): string {
  const s = until - store.storeTime();
  if (s <= 0) return "ended";
  if (s >= 2 * 86400) return `${Math.floor(s / 86400)} days left`;
  if (s >= 3600) return `${Math.floor(s / 3600)} h left`;
  return `${Math.max(1, Math.floor(s / 60))} min left`;
}

const norm = (t: string) => t.normalize("NFKC").toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
const itemKey = (i: StoreItem) => `${i.store}:${i.id}`;

function openStore(item: StoreItem, browser = false) {
  void api.storeOpen(item.link, browser).catch((e) => store.toast(String(e), "error"));
}

function itemArtUrl(item: StoreItem | null | undefined): string | undefined {
  return item?.image ? artUrl({ path: item.image, version: 0 }) : undefined;
}

function Image(props: { item: StoreItem; class?: string }) {
  return (
    <span class={`shop-art ${props.class ?? ""}`} style={{ background: placeholderArt(props.item.title) }}>
      <Show when={props.item.image}>{(p) => <Art src={artUrl({ path: p(), version: 0 })} title="" />}</Show>
    </span>
  );
}

/** The store's own formatting when it sent one (no currency code), else ours. */
function priceText(p: StorePrice, which: "final" | "original"): string {
  const formatted = which === "final" ? p.formatted_final : p.formatted_original;
  if (formatted) return formatted;
  if (which === "final" && p.final === 0) return "Free";
  return p.currency ? money(p[which], p.currency) : "";
}

function isFreeNow(item: StoreItem): boolean {
  const now = store.storeTime();
  return item.free_until != null && (item.free_from ?? 0) <= now && item.free_until > now;
}

function isUpcomingFree(item: StoreItem): boolean {
  return (item.free_from ?? 0) > store.storeTime();
}

function compactPrice(item: StoreItem, shelf?: string): string {
  if (isFreeNow(item)) return "Free to keep";
  if (isUpcomingFree(item)) return "Coming free";
  const p = item.price;
  if (!p || (p.original <= 0 && p.final <= 0)) {
    return shelf === "coming_soon" || item.details?.coming_soon ? "Coming soon" : "Free to play";
  }
  return priceText(p, "final");
}

function PriceTag(props: { item: StoreItem; shelf: string; hideDiscount?: boolean }) {
  const comingSoon = () => props.shelf === "coming_soon" || props.item.details?.coming_soon;
  const price = () => props.item.price;
  return (
    <Show
      when={price() && (price()!.original > 0 || price()!.final > 0) ? price() : null}
      fallback={<span class="shop-price-note">{comingSoon() ? "Coming soon" : "Free to play"}</span>}
    >
      {(p) => (
        <span class="shop-price">
          <Show when={!props.hideDiscount && p().discount_percent > 0}>
            <span class="shop-discount">−{p().discount_percent}%</span>
          </Show>
          <Show when={p().discount_percent > 0 && priceText(p(), "original")}>{(t) => <s>{t()}</s>}</Show>
          <strong>{priceText(p(), "final")}</strong>
        </span>
      )}
    </Show>
  );
}

/** "Very Positive · 12K" with a colour for how good it is. */
function ReviewLine(props: { item: StoreItem }) {
  const r = () => props.item.details?.review;
  const tone = () => {
    const p = r()?.percent_positive ?? 0;
    return p >= 80 ? "good" : p >= 60 ? "mixed" : "bad";
  };
  const count = () => new Intl.NumberFormat(undefined, { notation: "compact" }).format(r()?.count ?? 0);
  return (
    <Show when={r()}>
      {(rv) => (
        <span class={`shop-review ${tone()}`} title={`${rv().percent_positive}% of ${rv().count.toLocaleString()} reviews are positive`}>
          {rv().label || `${rv().percent_positive}%`} · {count()}
        </span>
      )}
    </Show>
  );
}

/** Spotlight tile along the bottom of the Store hero (matches Home's Recent tiles). */
function SpotlightTile(props: { item: StoreItem; selected: boolean; onSelect: () => void }) {
  const freeNow = () => isFreeNow(props.item);
  const upcoming = () => isUpcomingFree(props.item);
  const discount = () => props.item.price?.discount_percent ?? 0;
  return (
    <div
      class="card tile tile-home store-spot-tile"
      classList={{ selected: props.selected }}
      role="button"
      tabIndex={0}
      aria-label={props.item.title}
      onClick={() => props.onSelect()}
      onDblClick={() => openStore(props.item)}
      onKeyDown={(e) => {
        if (e.key === "Enter") openStore(props.item);
        else if (e.key === " ") {
          e.preventDefault();
          props.onSelect();
        }
      }}
    >
      <div class="card-art tile-art" style={{ background: placeholderArt(props.item.title) }}>
        <Show when={props.item.image}>{(p) => <Art src={artUrl({ path: p(), version: 0 })} title="" />}</Show>
        <div class="tile-shade" />
        <div class="card-badges">
          <PlatformBadge platform={props.item.store} size="sm" />
        </div>
        <div class="card-status-row">
          <Show when={freeNow()}>
            <span class="store-spot-badge free">Free</span>
          </Show>
          <Show when={!freeNow() && upcoming()}>
            <span class="store-spot-badge">Soon</span>
          </Show>
          <Show when={!freeNow() && !upcoming() && discount() > 0}>
            <span class="store-spot-badge deal">−{discount()}%</span>
          </Show>
        </div>
        <div class="tile-text">
          <span class="tile-title">{props.item.title}</span>
          <span class="tile-sub">{compactPrice(props.item)}</span>
        </div>
      </div>
    </div>
  );
}

function FreeCard(props: { item: StoreItem; owned: boolean }) {
  const upcoming = () => isUpcomingFree(props.item);
  return (
    <article class="free-card" classList={{ upcoming: upcoming() }}>
      <button class="free-card-art" onClick={() => openStore(props.item)} title={`Open on ${STORE_NAME[props.item.store]}`}>
        <Image item={props.item} />
        <span class="free-card-tag">
          <PlatformBadge platform={props.item.store} />
          {SHORT_NAME[props.item.store]}
        </span>
        <span class="free-card-flag">{upcoming() ? "Coming soon" : "Free now"}</span>
      </button>
      <div class="free-card-body">
        <h3>{props.item.title}</h3>
        <p class="muted">
          <Show
            when={upcoming()}
            fallback={
              <Show when={props.item.free_until} fallback="Free to keep for a limited time">
                {(u) => (
                  <>
                    Free until {dateFmt.format(u() * 1000)} · <strong class="free-left">{timeLeft(u())}</strong>
                  </>
                )}
              </Show>
            }
          >
            Free from {dateFmt.format(props.item.free_from! * 1000)}
          </Show>
        </p>
        <div class="free-card-foot">
          <Show when={props.item.price}>{(p) => <s class="muted">{money(p().original, p().currency)}</s>}</Show>
          <Show when={props.owned}>
            <span class="shop-owned">
              <Icon name="check" size={12} /> In library
            </span>
          </Show>
          <span class="spacer" />
          <button class="square-btn" title="Open in browser" onClick={() => openStore(props.item, true)}>
            <Icon name="external" size={15} />
          </button>
          <button
            class={upcoming() ? "btn btn-subtle" : "btn btn-primary"}
            disabled={upcoming()}
            onClick={() => openStore(props.item)}
          >
            {upcoming() ? "Upcoming" : `Claim on ${SHORT_NAME[props.item.store]}`}
          </button>
        </div>
      </div>
    </article>
  );
}

interface Wish {
  appid: number;
  title: string;
  country: string | null;
  target: number | null;
}

const wishes = () => (store.settings()["ui:wishlist"] as Wish[] | undefined) ?? [];
const country = () => store.storeFeed()?.country ?? null;
async function saveWishes(next: Wish[]) {
  try {
    await store.setSetting("ui:wishlist", next);
  } catch (e) { store.toast(String(e), "error"); }
}

function WishButton(props: { item: StoreItem }) {
  const id = () => Number(props.item.id);
  const saved = () => wishes().some(w => w.appid === id());
  function toggle() {
    if (saved()) void saveWishes(wishes().filter(w => w.appid !== id()));
    else void saveWishes([...wishes(), { appid: id(), title: props.item.title, country: country(), target: null }]);
  }
  return <Show when={props.item.link.kind === "steam_app"}>
    <button class="btn wish-btn" aria-pressed={saved()} onClick={toggle}>
      <Icon name="star" size={14} solid={saved()} />{saved() ? "Wishlisted" : "Wishlist"}
    </button>
  </Show>;
}

function Wishlist() {
  const price = (id: number) => (store.settings()["store:wish_prices"] as Record<string, StorePrice> | undefined)?.[(country() ?? "") + ":" + id];
  return <Show when={wishes().length}>
    <details class="wishlist settings-card">
      <summary>Steam wishlist · {wishes().length}</summary>
      <p class="hint">Set a target in your Store region’s currency. Alerts run when the Store refreshes.</p>
      <For each={wishes()}>{wish => {
        let target!: HTMLInputElement;
        return <form class="storage-line" onSubmit={e => {
          e.preventDefault();
          const value = target.value === "" ? null : Math.round(target.valueAsNumber * 100);
          void saveWishes(wishes().map(w => w.appid === wish.appid ? { ...w, target: value, country: country() } : w));
        }}>
          <button type="button" class="session-title-btn" onClick={() => store.act(() => api.storeOpen({ kind: "steam_app", appid: wish.appid }, false))}>{wish.title}</button>
          <Show when={wish.country === country()} fallback={<span>Save again for this region</span>}>
            <Show when={price(wish.appid)}>{p => <span>{priceText(p(), "final")}</span>}</Show>
          </Show>
          <label>Target · {country() ?? "Auto"}
            <input type="number" min="0" step="0.01" max="100000000" placeholder="No alert" ref={target}
              value={wish.target == null ? "" : wish.target / 100} />
          </label>
          <button class="btn" type="submit">Save</button>
          <button type="button" class="icon-btn-flat" title="Remove from wishlist" onClick={() => saveWishes(wishes().filter(w => w.appid !== wish.appid))}><Icon name="close" /></button>
        </form>;
      }}</For>
    </details>
  </Show>;
}

function ShopCard(props: { item: StoreItem; shelf: string; owned: boolean }) {
  const discount = () => props.item.price?.discount_percent ?? 0;
  const tooltip = () => {
    const d = props.item.details;
    return [`Open ${props.item.title} on Steam`, d?.description, d?.tags.length ? d.tags.join(" · ") : null]
      .filter(Boolean)
      .join("\n\n");
  };
  return (
    <article class="shop-card">
      <button class="shop-card-main" onClick={() => openStore(props.item)} title={tooltip()}>
        <span class="shop-card-media">
          <Image item={props.item} />
          <Show when={discount() > 0 || props.owned}>
            <span class="shop-card-pills">
              <Show when={props.owned}>
                <span class="shop-pill-owned">
                  <Icon name="check" size={11} /> In library
                </span>
              </Show>
              <Show when={discount() > 0}>
                <span class="shop-discount">−{discount()}%</span>
              </Show>
            </span>
          </Show>
        </span>
        <span class="shop-card-text">
          <span class="shop-title">{props.item.title}</span>
          <Show when={props.item.details?.tags.length || props.item.details?.review}>
            <span class="shop-subline">
              <ReviewLine item={props.item} />
              <Show when={props.item.details?.review && props.item.details?.tags.length}>
                <span class="muted">·</span>
              </Show>
              <Show when={props.item.details?.tags.length}>
                <span class="shop-tags">{props.item.details!.tags.slice(0, 2).join(", ")}</span>
              </Show>
            </span>
          </Show>
          <span class="shop-meta">
            <PriceTag item={props.item} shelf={props.shelf} hideDiscount />
            <Show when={props.item.discount_until}>
              {(u) => <span class="shop-ends">Ends {relativeTime(u())}</span>}
            </Show>
          </span>
        </span>
      </button>
      <WishButton item={props.item} />
    </article>
  );
}

/** Compact popover for store preferences so the page stays clutter-free. */
function StorePrefsMenu() {
  const [open, setOpen] = createSignal(false);
  let root!: HTMLDivElement;
  onMount(() => {
    const onDown = (e: PointerEvent) => open() && !root.contains(e.target as Node) && setOpen(false);
    window.addEventListener("pointerdown", onDown);
    onCleanup(() => window.removeEventListener("pointerdown", onDown));
  });
  return (
    <div class="popover-wrap" ref={root}>
      <button
        class="square-btn"
        classList={{ active: open() }}
        title="Store preferences"
        aria-label="Store preferences"
        onClick={() => setOpen(!open())}
      >
        <Icon name="sliders" size={15} />
      </button>
      <Show when={open()}>
        <div class="popover store-prefs-popover">
          <div class="section-label">Store preferences</div>
          <StoreToggles />
          <p class="hint">Pages open in Steam or Epic when installed. Purchases happen in each store.</p>
        </div>
      </Show>
    </div>
  );
}

/** Genres to browse by (Steam tag ids). */
const GENRES: [number, string][] = [
  [19, "Action"],
  [21, "Adventure"],
  [122, "RPG"],
  [9, "Strategy"],
  [599, "Simulation"],
  [1695, "Open World"],
  [1662, "Survival"],
  [1774, "Shooter"],
  [1667, "Horror"],
  [1664, "Puzzle"],
  [1685, "Co-op"],
  [1742, "Story Rich"],
  [1625, "Platformer"],
  [3959, "Roguelite"],
  [1643, "Building"],
  [699, "Racing"],
  [701, "Sports"],
  [1743, "Fighting"],
  [597, "Casual"],
  [97376, "Cozy"],
  [3799, "Visual Novel"],
];
const MAX_GENRES = 3;

const SORTS: [DiscoverSort, string][] = [
  ["relevance", "Best match"],
  ["top_sellers", "Top sellers"],
  ["newest", "Newest"],
  ["price_low", "Lowest price"],
];
const PRICES: [DiscoverPrice, string][] = [
  ["any", "Any price"],
  ["free", "Free"],
  ["on_sale", "On sale"],
];

/** Search / browse state for the Steam section. Empty = show the curated shelves. */
function createDiscover() {
  const [term, setTerm] = createSignal("");
  const [tags, setTags] = createSignal<number[]>([]);
  const [sort, setSort] = createSignal<DiscoverSort>("relevance");
  const [price, setPrice] = createSignal<DiscoverPrice>("any");
  const [items, setItems] = createSignal<StoreItem[]>([]);
  const [next, setNext] = createSignal<number | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const active = () => term().trim() !== "" || tags().length > 0 || price() !== "any" || sort() !== "relevance";

  let request = 0;
  let timer: number | undefined;
  onCleanup(() => clearTimeout(timer));

  async function run(start: number) {
    const id = ++request;
    const query: DiscoverQuery = { term: term().trim(), tags: tags(), sort: sort(), price: price(), start };
    setLoading(true);
    setError(null);
    try {
      const page = await api.storeDiscover(query);
      if (id !== request) return;
      const have = new Set(start === 0 ? [] : items().map((i) => i.id));
      setItems([...(start === 0 ? [] : items()), ...page.items.filter((i) => !have.has(i.id))]);
      setNext(page.next);
    } catch (e) {
      if (id === request) setError(String(e));
    } finally {
      if (id === request) setLoading(false);
    }
  }

  function refresh(delay = 0) {
    clearTimeout(timer);
    request++;
    if (!active()) {
      setItems([]);
      setNext(null);
      setLoading(false);
      setError(null);
      return;
    }
    setLoading(true);
    setNext(null);
    timer = window.setTimeout(() => void run(0), delay);
  }

  return {
    term,
    tags,
    sort,
    price,
    items,
    next,
    loading,
    error,
    active,
    setTerm(v: string) {
      setTerm(v);
      refresh(350);
    },
    toggleTag(id: number) {
      const cur = tags();
      if (cur.includes(id)) setTags(cur.filter((t) => t !== id));
      else if (cur.length < MAX_GENRES) setTags([...cur, id]);
      else return store.toast(`Pick up to ${MAX_GENRES} genres; games must match all of them.`, "info");
      refresh();
    },
    setSort(v: DiscoverSort) {
      setSort(v);
      refresh();
    },
    setPrice(v: DiscoverPrice) {
      setPrice(v);
      refresh();
    },
    clear() {
      setTerm("");
      setTags([]);
      setSort("relevance");
      setPrice("any");
      refresh();
    },
    more() {
      const n = next();
      if (n != null && !loading()) void run(n);
    },
    refresh,
  };
}

/** Steam games like the ones the user plays most, minus ones they have. */
function ForYou(props: { isOwned: (i: StoreItem) => boolean }) {
  const [recs, setRecs] = createSignal<Recommendations | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [showAll, setShowAll] = createSignal(false);

  async function load(force = false) {
    setLoading(true);
    setError(null);
    try {
      setRecs(await api.storeRecommendations(force));
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }
  onMount(() => void load());
  createEffect(on(store.region, () => void load(), { defer: true }));

  const items = () => (recs()?.items ?? []).filter((i) => !props.isOwned(i));
  const shown = () => (showAll() ? items() : items().slice(0, 8));
  const reason = () => {
    const r = recs();
    if (!r?.tags.length) return "Based on the genres you play most";
    const games = r.based_on.length ? `Because you play ${r.based_on.slice(0, 3).join(", ")}` : "From what you play";
    return `${games} · ${r.tags.slice(0, 3).join(", ")}`;
  };

  return (
    <section class="store-section">
      <header class="store-section-head">
        <div>
          <h2>Recommended for you</h2>
          <p class="muted">{reason()}</p>
        </div>
        <button
          class="btn"
          title="Refresh recommendations"
          disabled={loading()}
          onClick={() => load(true)}
        >
          <span classList={{ spin: loading() }}>
            <Icon name="refresh" size={14} />
          </span>
          Refresh
        </button>
      </header>
      <Show when={!error()} fallback={<p class="act-empty">Couldn't load recommendations: {error()}</p>}>
        <Show
          when={items().length}
          fallback={
            <p class="act-empty">
              {loading()
                ? "Finding games you might like…"
                : "Play a few games and recommendations based on what you enjoy will appear here."}
            </p>
          }
        >
          <div class="shop-grid">
            <For each={shown()}>{(i) => <ShopCard item={i} shelf="for_you" owned={false} />}</For>
          </div>
          <Show when={items().length > 8}>
            <div class="store-more">
              <button class="btn btn-subtle" onClick={() => setShowAll(!showAll())}>
                {showAll() ? "Show fewer" : `Show all ${items().length}`}
              </button>
            </div>
          </Show>
        </Show>
      </Show>
    </section>
  );
}

export function StoreView(props: {
  onBackdrop?: (src: string | undefined) => void;
  onScrollProgress?: (p: number) => void;
}) {
  let scroller!: HTMLDivElement;
  let catalogEl!: HTMLDivElement;
  let searchInput!: HTMLInputElement;
  let spotRow: HTMLDivElement | undefined;

  const [shelf, setShelf] = createSignal("specials");
  const [spotlightKey, setSpotlightKey] = createSignal<string | null>(null);
  const [fit, setFit] = createSignal(5);
  const discover = createDiscover();

  onMount(() => {
    void store.loadStore();
    const onKey = (e: KeyboardEvent) => {
      if (store.page() !== "store" || store.quick() || store.tv() || document.querySelector(".modal-backdrop")) return;
      const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
      if ((e.key === "/" && !typing) || (e.key === "f" && e.ctrlKey)) {
        e.preventDefault();
        jumpToSearch();
      }
    };
    window.addEventListener("keydown", onKey);
    onCleanup(() => window.removeEventListener("keydown", onKey));
  });

  createEffect(on(store.region, () => discover.refresh(), { defer: true }));

  const feed = () => store.storeFeed();
  const owned = createMemo(() => new Set(store.games().flatMap(g => [
    norm(g.title), ...g.sources.map(s => s.platform + ":" + s.platform_game_id)
  ]).filter(Boolean)));
  const isOwned = (i: StoreItem) => owned().has(itemKey(i)) || owned().has(norm(i.title));
  const currentShelf = createMemo(() => feed()?.steam.find((s) => s.id === shelf()) ?? feed()?.steam[0]);
  const epicOn = () => store.settings()["store:epic_free"] === true;
  const giveaways = createMemo(() => (feed()?.free ?? []).filter((item) =>
    (item.free_until ?? Infinity) > store.storeTime() && (item.store !== "epic" || epicOn())
  ));

  /** Up to 6 spotlight candidates: free-now games first, then top Steam specials/sellers. */
  const spotlights = createMemo<StoreItem[]>(() => {
    const f = feed();
    if (!f) return [];
    const seen = new Set<string>();
    const list: StoreItem[] = [];
    const add = (items: StoreItem[]) => {
      for (const i of items) {
        if (list.length >= 6) break;
        const k = itemKey(i);
        if (!seen.has(k)) {
          seen.add(k);
          list.push(i);
        }
      }
    };
    add(giveaways().filter((i) => isFreeNow(i)));
    add(f.steam.find((s) => s.id === "specials")?.items ?? []);
    add(f.steam.find((s) => s.id === "top_sellers")?.items ?? []);
    add(giveaways());
    return list;
  });

  const featured = createMemo(() => {
    const list = spotlights();
    const k = spotlightKey();
    return (k ? list.find((i) => itemKey(i) === k) : null) ?? list[0] ?? null;
  });

  // Push the spotlight game's art into the app's full-bleed backdrop (mirrors Home).
  createEffect(() => {
    props.onBackdrop?.(itemArtUrl(featured()));
  });
  onCleanup(() => {
    props.onBackdrop?.(undefined);
    props.onScrollProgress?.(0);
  });

  // Fit spotlight tiles cleanly across the hero shelf (matches HomeView).
  const TILE_MIN = 228;
  const GAP = 16;
  onMount(() => {
    const ro = new ResizeObserver(() => {
      if (!spotRow) return;
      setFit(Math.max(1, Math.min(5, Math.floor((spotRow.clientWidth + GAP) / (TILE_MIN + GAP)))));
    });
    const watch = () => spotRow && ro.observe(spotRow);
    queueMicrotask(watch);
    createEffect(on(() => spotlights().length > 0, () => queueMicrotask(watch)));
    onCleanup(() => ro.disconnect());
  });
  const shownSpots = () => spotlights().slice(0, fit());

  function onScroll() {
    const h = Math.max(1, scroller.clientHeight);
    const p = Math.min(1, scroller.scrollTop / h);
    props.onScrollProgress?.(p);
  }

  function scrollToCatalog() {
    catalogEl?.scrollIntoView({ behavior: "smooth", block: "start" });
  }

  function jumpToSearch() {
    catalogEl?.scrollIntoView({ behavior: "smooth", block: "start" });
    setTimeout(() => {
      searchInput?.focus();
      searchInput?.select();
    }, 260);
  }

  const heroCta = (item: StoreItem) => {
    if (isFreeNow(item)) return `Claim on ${SHORT_NAME[item.store]}`;
    if (isUpcomingFree(item)) return `Preview on ${SHORT_NAME[item.store]}`;
    return `View on ${SHORT_NAME[item.store]}`;
  };

  return (
    <div class="scroller store-scroller" ref={scroller} onScroll={onScroll}>
      {/* Top full-viewport cinematic Store Hero (mirrors Home) */}
      <section class="home store-hero">
        <Show
          when={featured()}
          fallback={
            <div class="home-info">
              <h1 class="home-title">Store</h1>
              <p class="home-meta-row">
                {store.storeLoading()
                  ? "Loading featured deals and free giveaways…"
                  : "Browse Steam deals, recommendations, and free-to-keep giveaways."}
              </p>
              <div class="home-actions">
                <button class="btn btn-primary btn-lg" disabled={store.storeLoading()} onClick={() => store.loadStore(true)}>
                  <Icon name="refresh" size={15} /> Refresh store
                </button>
              </div>
            </div>
          }
        >
          {(item) => {
            const freeNow = () => isFreeNow(item());
            const upcoming = () => isUpcomingFree(item());
            const discount = () => item().price?.discount_percent ?? 0;
            return (
              <div class="home-info">
                <div class="store-hero-eyebrow">
                  <Show when={freeNow()}>
                    <span class="store-hero-pill free">
                      Free to keep
                      <Show when={item().free_until}>{(u) => <> · {timeLeft(u())}</>}</Show>
                    </span>
                  </Show>
                  <Show when={!freeNow() && upcoming()}>
                    <span class="store-hero-pill">
                      Coming free
                      <Show when={item().free_from}>{(f) => <> · {dateFmt.format(f() * 1000)}</>}</Show>
                    </span>
                  </Show>
                  <Show when={!freeNow() && !upcoming() && discount() > 0}>
                    <span class="store-hero-pill deal">
                      −{discount()}% off
                      <Show when={item().discount_until}>{(u) => <> · ends {relativeTime(u())}</>}</Show>
                    </span>
                  </Show>
                  <Show when={!freeNow() && !upcoming() && discount() === 0}>
                    <span class="store-hero-pill">Featured on {STORE_NAME[item().store]}</span>
                  </Show>
                </div>

                <h1 class="home-title">{item().title}</h1>

                <div class="home-meta-row">
                  <PlatformBadge platform={item().store} size="sm" />
                  <span>{STORE_NAME[item().store]}</span>
                  <span class="home-meta-dot" aria-hidden="true" />
                  <Show
                    when={!freeNow() && !upcoming()}
                    fallback={
                      <span class="store-hero-price">
                        <Show when={item().price}>{(p) => <s>{priceText(p(), "original")}</s>}</Show>
                        <strong>Free</strong>
                      </span>
                    }
                  >
                    <span class="store-hero-price">
                      <PriceTag item={item()} shelf="specials" hideDiscount />
                    </span>
                  </Show>
                  <Show when={isOwned(item())}>
                    <span class="home-meta-dot" aria-hidden="true" />
                    <span class="store-hero-owned">
                      <Icon name="check" size={12} /> In library
                    </span>
                  </Show>
                </div>

                <div class="home-actions">
                  <button class="btn btn-primary btn-lg" onClick={() => openStore(item())}>
                    {heroCta(item())}
                  </button>
                  <WishButton item={item()} />
                  <button class="btn-glass" onClick={() => openStore(item(), true)}>
                    <Icon name="external" size={15} /> Browser
                  </button>
                  <button class="btn-glass" onClick={jumpToSearch}>
                    <Icon name="search" size={15} /> Search
                  </button>
                </div>
              </div>
            );
          }}
        </Show>

        <Show when={shownSpots().length > 0}>
          <div class="home-shelf">
            <div class="home-shelf-head">
              <span class="home-shelf-label">Featured &amp; free</span>
              <button class="home-view-all" onClick={scrollToCatalog}>
                Browse catalog
                <Icon name="arrowRight" size={14} />
              </button>
            </div>
            <div class="home-row" ref={spotRow} style={{ "--fit": String(shownSpots().length) }}>
              <For each={shownSpots()}>
                {(item) => (
                  <SpotlightTile
                    item={item}
                    selected={featured() != null && itemKey(featured()!) === itemKey(item)}
                    onSelect={() => setSpotlightKey(itemKey(item))}
                  />
                )}
              </For>
            </div>
          </div>
        </Show>
      </section>

      {/* Scroll-down open Store Catalog (mirrors Library's calm, zero-clutter layout) */}
      <div class="store-catalog" ref={catalogEl}>
        <div class="store-catalog-inner">
          <div class="store-toolbar">
            <div class="store-toolbar-main">
              <div class="search store-search">
                <Icon name="search" size={15} />
                <input
                  ref={searchInput}
                  type="search"
                  placeholder="Search Steam catalog…"
                  aria-label="Search the Steam store"
                  value={discover.term()}
                  onInput={(e) => discover.setTerm(e.currentTarget.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Escape") {
                      discover.setTerm("");
                      e.currentTarget.blur();
                    }
                  }}
                  spellcheck={false}
                />
                <Show
                  when={discover.term()}
                  fallback={
                    <kbd class="search-kbd" aria-hidden="true">
                      /
                    </kbd>
                  }
                >
                  <button class="search-clear" title="Clear search" onClick={() => discover.setTerm("")}>
                    <Icon name="close" size={13} />
                  </button>
                </Show>
              </div>

              <select
                class="select store-filter-select"
                aria-label="Sort results"
                value={discover.sort()}
                onChange={(e) => discover.setSort(e.currentTarget.value as DiscoverSort)}
              >
                <For each={SORTS}>{([id, label]) => <option value={id}>{label}</option>}</For>
              </select>

              <select
                class="select store-filter-select"
                aria-label="Price"
                value={discover.price()}
                onChange={(e) => discover.setPrice(e.currentTarget.value as DiscoverPrice)}
              >
                <For each={PRICES}>{([id, label]) => <option value={id}>{label}</option>}</For>
              </select>

              <Show when={discover.active()}>
                <button class="btn btn-subtle" onClick={() => discover.clear()}>
                  Clear
                </button>
              </Show>
            </div>

            <div class="store-toolbar-right">
              <RegionSelect />
              <button
                class="square-btn"
                title={feed() ? `Refresh (updated ${relativeTime(feed()!.fetched_at).toLowerCase()})` : "Refresh store"}
                disabled={store.storeLoading()}
                onClick={() => store.loadStore(true)}
              >
                <span classList={{ spin: store.storeLoading() }}>
                  <Icon name="refresh" size={15} />
                </span>
              </button>
              <StorePrefsMenu />
            </div>
          </div>

          <div class="chips-row store-genres" role="group" aria-label="Genres">
            <For each={GENRES}>
              {([id, name]) => (
                <button
                  class="chip"
                  classList={{ active: discover.tags().includes(id) }}
                  aria-pressed={discover.tags().includes(id)}
                  onClick={() => discover.toggleTag(id)}
                >
                  {name}
                </button>
              )}
            </For>
          </div>

          <Wishlist />
          <Show when={feed()?.errors.length}>
            <div class="store-errors">
              <Icon name="warning" size={16} />
              <span>
                Couldn't reach part of the store: {feed()!.errors.join(" · ")}
                <Show when={feed()!.fetched_at}> Showing what was loaded {relativeTime(feed()!.fetched_at)}.</Show>
              </span>
            </div>
          </Show>

          <Show
            when={!discover.active()}
            fallback={
              <section class="store-section">
                <header class="store-section-head">
                  <div>
                    <h2>{discover.term().trim() ? `Results for “${discover.term().trim()}”` : "Filtered catalog"}</h2>
                    <p class="muted">
                      {discover.loading() && !discover.items().length
                        ? "Searching Steam…"
                        : `${discover.items().length} game${discover.items().length === 1 ? "" : "s"}`}
                    </p>
                  </div>
                </header>
                <Show when={!discover.error()} fallback={<p class="act-empty">Couldn't search the store: {discover.error()}</p>}>
                  <Show
                    when={discover.items().length}
                    fallback={
                      <p class="act-empty">
                        {discover.loading() ? "Searching Steam…" : "No games match. Try fewer genres or another search."}
                      </p>
                    }
                  >
                    <div class="shop-grid">
                      <For each={discover.items()}>{(i) => <ShopCard item={i} shelf="search" owned={isOwned(i)} />}</For>
                    </div>
                    <Show when={discover.next() != null}>
                      <div class="store-more">
                        <button class="btn" disabled={discover.loading()} onClick={() => discover.more()}>
                          {discover.loading() ? "Loading…" : "Show more"}
                        </button>
                      </div>
                    </Show>
                  </Show>
                </Show>
              </section>
            }
          >
            <Show when={feed()} fallback={<p class="act-empty">{store.storeLoading() ? "Loading the stores…" : "Not loaded yet."}</p>}>
              {(f) => (
                <>
                  <Show when={giveaways().length > 0 || !epicOn()}>
                    <section class="store-section">
                      <header class="store-section-head">
                        <div>
                          <h2>Free to keep</h2>
                          <p class="muted">Claim in the store before the timer runs out</p>
                        </div>
                      </header>
                      <Show when={giveaways().length > 0}>
                        <div class="free-grid">
                          <For each={giveaways()}>{(i) => <FreeCard item={i} owned={isOwned(i)} />}</For>
                        </div>
                      </Show>
                      <Show when={!epicOn()}>
                        <div class="store-optin">
                          <PlatformBadge platform="epic" size="md" />
                          <div>
                            <strong>Include weekly Epic Games Store giveaways</strong>
                            <p class="hint">Uses Epic's public free-games feed — no sign-in, nothing sent about you.</p>
                          </div>
                          <button class="btn btn-primary" onClick={() => setStorePreference("store:epic_free", true)}>
                            Enable
                          </button>
                        </div>
                      </Show>
                    </section>
                  </Show>

                  <ForYou isOwned={isOwned} />

                  <section class="store-section">
                    <header class="store-section-head store-shelves-head">
                      <h2 class="store-steam-heading">
                        <PlatformBadge platform="steam" size="md" /> Steam highlights
                      </h2>
                      <div class="tabbar" role="tablist" aria-label="Steam lists">
                        <For each={f().steam}>
                          {(s) => (
                            <button
                              role="tab"
                              class="tab"
                              aria-selected={currentShelf()?.id === s.id}
                              classList={{ active: currentShelf()?.id === s.id }}
                              onClick={() => setShelf(s.id)}
                            >
                              {s.title}
                            </button>
                          )}
                        </For>
                      </div>
                    </header>
                    <Show when={currentShelf()?.items.length} fallback={<p class="act-empty">Nothing in this list right now.</p>}>
                      <div class="shop-grid">
                        <For each={currentShelf()!.items}>
                          {(i) => <ShopCard item={i} shelf={currentShelf()!.id} owned={isOwned(i)} />}
                        </For>
                      </div>
                    </Show>
                  </section>
                </>
              )}
            </Show>
          </Show>
        </div>
      </div>
    </div>
  );
}
