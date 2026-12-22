import { For, Show, createMemo, createSignal, onMount } from "solid-js";
import { api, artUrl } from "../api";
import { placeholderArt, relativeTime } from "../format";
import { store } from "../store";
import type { StoreItem, StorePrice } from "../types";
import { Art } from "./GameCard";
import { Icon } from "./Icon";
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
  const s = until - Date.now() / 1000;
  if (s <= 0) return "ended";
  if (s >= 2 * 86400) return `${Math.floor(s / 86400)} days left`;
  if (s >= 3600) return `${Math.floor(s / 3600)} h left`;
  return `${Math.max(1, Math.floor(s / 60))} min left`;
}

/** Store regions (each store prices per region, in its currency). */
const REGIONS: [string, string][] = [
  ["PH", "Philippines · PHP"],
  ["US", "United States · USD"],
  ["GB", "United Kingdom · GBP"],
  ["DE", "Euro area · EUR"],
  ["CA", "Canada · CAD"],
  ["AU", "Australia · AUD"],
  ["NZ", "New Zealand · NZD"],
  ["JP", "Japan · JPY"],
  ["KR", "South Korea · KRW"],
  ["CN", "China · CNY"],
  ["HK", "Hong Kong · HKD"],
  ["TW", "Taiwan · TWD"],
  ["SG", "Singapore · SGD"],
  ["MY", "Malaysia · MYR"],
  ["ID", "Indonesia · IDR"],
  ["TH", "Thailand · THB"],
  ["VN", "Vietnam · VND"],
  ["IN", "India · INR"],
  ["AE", "United Arab Emirates · AED"],
  ["SA", "Saudi Arabia · SAR"],
  ["ZA", "South Africa · ZAR"],
  ["BR", "Brazil · BRL"],
  ["MX", "Mexico · MXN"],
  ["PL", "Poland · PLN"],
  ["NO", "Norway · NOK"],
  ["CH", "Switzerland · CHF"],
  ["UA", "Ukraine · UAH"],
];

const norm = (t: string) => t.toLowerCase().replace(/[^a-z0-9]/g, "");

function open(item: StoreItem, browser = false) {
  void api.storeOpen(item.link, browser).catch((e) => store.toast(String(e), "error"));
}

function Image(props: { item: StoreItem; class?: string }) {
  return (
    <span class={`shop-art ${props.class ?? ""}`} style={{ background: placeholderArt(props.item.title) }}>
      <Show when={props.item.image}>{(p) => <Art src={artUrl({ path: p(), version: 0 })} title="" />}</Show>
    </span>
  );
}

function PriceTag(props: { price: StorePrice | null; shelf: string }) {
  return (
    <Show
      when={props.price && (props.price.original > 0 || props.price.final > 0) ? props.price : null}
      fallback={<span class="shop-price-note">{props.shelf === "coming_soon" ? "Coming soon" : "Free to play"}</span>}
    >
      {(p) => (
        <span class="shop-price">
          <Show when={p().discount_percent > 0}>
            <span class="shop-discount">−{p().discount_percent}%</span>
            <s>{money(p().original, p().currency)}</s>
          </Show>
          <strong>{p().final === 0 ? "Free" : money(p().final, p().currency)}</strong>
        </span>
      )}
    </Show>
  );
}

function FreeCard(props: { item: StoreItem; owned: boolean }) {
  const now = Date.now() / 1000;
  const upcoming = () => (props.item.free_from ?? 0) > now;
  return (
    <article class="free-card" classList={{ upcoming: upcoming() }}>
      <button class="free-card-art" onClick={() => open(props.item)} title={`Open on ${STORE_NAME[props.item.store]}`}>
        <Image item={props.item} />
        <span class="free-card-tag">
          <PlatformBadge platform={props.item.store} />
          {SHORT_NAME[props.item.store]}
        </span>
        <span class="free-card-flag">{upcoming() ? "Coming free" : "Free now"}</span>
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
            <span class="shop-owned">In your library</span>
          </Show>
          <span class="spacer" />
          <button class="square-btn" title="Open in browser" onClick={() => open(props.item, true)}>
            <Icon name="external" size={16} />
          </button>
          <button class="btn btn-primary" disabled={upcoming()} onClick={() => open(props.item)}>
            {upcoming() ? "Not yet" : `Get it on ${SHORT_NAME[props.item.store]}`}
          </button>
        </div>
      </div>
    </article>
  );
}

function ShopCard(props: { item: StoreItem; shelf: string; owned: boolean }) {
  return (
    <article class="shop-card">
      <button class="shop-card-main" onClick={() => open(props.item)} title={`Open ${props.item.title} on Steam`}>
        <Image item={props.item} />
        <span class="shop-card-text">
          <span class="shop-title">{props.item.title}</span>
          <span class="shop-meta">
            <PriceTag price={props.item.price} shelf={props.shelf} />
            <Show when={props.owned}>
              <span class="shop-owned">Owned</span>
            </Show>
          </span>
          <Show when={props.item.discount_until}>
            {(u) => <span class="shop-ends">Sale ends {relativeTime(u())}</span>}
          </Show>
        </span>
      </button>
    </article>
  );
}

export function StoreView() {
  const [shelf, setShelf] = createSignal("specials");
  onMount(() => void store.loadStore());
  const feed = () => store.storeFeed();
  const owned = createMemo(() => new Set(store.games().map((g) => norm(g.title))));
  const isOwned = (i: StoreItem) => owned().has(norm(i.title));
  const currentShelf = createMemo(() => feed()?.steam.find((s) => s.id === shelf()) ?? feed()?.steam[0]);
  const epicOn = () => store.settings()["store:epic_free"] === true;
  const notifyOn = () => store.settings()["store:notify_free"] !== false;
  const autoOn = () => store.settings()["store:auto_refresh"] !== false;

  /** The OS region the backend used when no region is chosen. */
  const autoRegion = () => (store.settings()["store:country"] ? null : feed()?.country);
  async function toggleRegion(cc: string) {
    await store.setSetting("store:country", cc).catch((e) => store.toast(String(e), "error"));
    await store.loadStore(true);
  }

  async function toggle(key: string, value: boolean, refetch = false) {
    await store.setSetting(key, value).catch((e) => store.toast(String(e), "error"));
    if (refetch) await store.loadStore(true);
  }

  return (
    <div class="stats-scroll">
      <div class="act store-page">
        <header class="page-head">
          <div>
            <h1>Store</h1>
            <p>Free games and what's new on Steam and Epic. Purchases happen in each store.</p>
          </div>
          <div class="act-tools">
            <Show when={feed()}>
              {(f) => <span class="muted">Updated {relativeTime(f().fetched_at).toLowerCase()}</span>}
            </Show>
            <label class="store-region" title="Each store has its own prices per region. This only changes what's shown; you buy in your account's region.">
              <span>Prices</span>
              <select
                class="select"
                value={String(store.settings()["store:country"] ?? "")}
                disabled={store.storeLoading()}
                onChange={(e) => toggleRegion(e.currentTarget.value)}
              >
                <option value="">Automatic{autoRegion() ? ` (${autoRegion()})` : ""}</option>
                <For each={REGIONS}>{([cc, label]) => <option value={cc}>{label}</option>}</For>
              </select>
            </label>
            <button class="btn" disabled={store.storeLoading()} onClick={() => store.loadStore(true)}>
              <span classList={{ spin: store.storeLoading() }}>
                <Icon name="refresh" size={15} />
              </span>
              Refresh
            </button>
          </div>
        </header>

        <Show when={feed()?.errors.length}>
          <div class="store-errors">
            <Icon name="warning" size={16} />
            <span>
              Couldn't reach part of the store: {feed()!.errors.join(" · ")}
              <Show when={feed()!.fetched_at}> Showing what was loaded {relativeTime(feed()!.fetched_at)}.</Show>
            </span>
          </div>
        </Show>

        <Show when={feed()} fallback={<p class="muted">{store.storeLoading() ? "Loading the stores…" : "Not loaded yet."}</p>}>
          {(f) => (
            <>
              <section class="act-card">
                <header class="act-card-head">
                  <h3>Free to keep</h3>
                  <span class="muted">Claim them in the store before the timer runs out</span>
                </header>
                <Show
                  when={f().free.length}
                  fallback={
                    <p class="act-empty">
                      No free-to-keep games right now
                      {epicOn() ? "" : " on Steam"}.{notifyOn() ? " You'll get a notification when one shows up." : ""}
                    </p>
                  }
                >
                  <div class="free-grid">
                    <For each={f().free}>{(i) => <FreeCard item={i} owned={isOwned(i)} />}</For>
                  </div>
                </Show>
                <Show when={!epicOn()}>
                  <div class="store-optin">
                    <PlatformBadge platform="epic" size="lg" />
                    <div>
                      <strong>Also show Epic Games Store free games</strong>
                      <p class="hint">
                        Epic gives away games every week. This reads the public list behind store.epicgames.com/free-games
                        — no sign-in, nothing sent about you. It isn't an official API, so it's off until you turn it on.
                      </p>
                    </div>
                    <button class="btn btn-primary" onClick={() => toggle("store:epic_free", true, true)}>
                      Turn on
                    </button>
                  </div>
                </Show>
              </section>

              <section class="act-card">
                <header class="act-card-head">
                  <h3>
                    <PlatformBadge platform="steam" /> Steam
                  </h3>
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

              <section class="act-card store-settings">
                <header class="act-card-head">
                  <h3>Store settings</h3>
                </header>
                <label class="toggle">
                  <input type="checkbox" checked={autoOn()} onChange={(e) => toggle("store:auto_refresh", e.currentTarget.checked)} />
                  Check the stores in the background every few hours
                </label>
                <label class="toggle">
                  <input type="checkbox" checked={notifyOn()} disabled={!autoOn()} onChange={(e) => toggle("store:notify_free", e.currentTarget.checked)} />
                  Notify me when a game becomes free to keep
                </label>
                <label class="toggle">
                  <input type="checkbox" checked={epicOn()} onChange={(e) => toggle("store:epic_free", e.currentTarget.checked, true)} />
                  Include Epic Games Store free games (unofficial public feed)
                </label>
                <p class="hint">
                  Store pages open in the Steam or Epic launcher when it's installed, where you're already signed in;
                  otherwise in your browser. Uni Launcher never handles payments or store logins.
                </p>
              </section>
            </>
          )}
        </Show>
      </div>
    </div>
  );
}
