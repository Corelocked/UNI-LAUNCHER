import { For } from "solid-js";
import { store } from "../store";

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

export async function setStorePreference(key: string, value: string | boolean) {
  try {
    await store.setSetting(key, value);
    if (key === "store:country" || key === "store:epic_free") {
      if (store.page() === "store" || store.storeFeed() || store.storeLoading()) await store.loadStore(true);
    }
  } catch (e) {
    store.toast(String(e), "error");
  }
}

export function RegionSelect() {
  const autoRegion = () => store.settings()["store:country"] ? null : store.storeFeed()?.country;
  return (
    <select
      class="select store-region-select"
      aria-label="Store price region"
      title="Prices shown per region; purchases happen in your account's region."
      value={String(store.settings()["store:country"] ?? "")}
      disabled={store.storeLoading()}
      onChange={(e) => setStorePreference("store:country", e.currentTarget.value)}
    >
      <option value="">Auto{autoRegion() ? ` (${autoRegion()})` : ""}</option>
      <For each={REGIONS}>{([cc, label]) => <option value={cc}>{label}</option>}</For>
    </select>
  );
}

export function StoreToggles() {
  return (
    <For each={[
      ["store:auto_refresh", "Background refresh"],
      ["store:notify_free", "Free game alerts"],
      ["store:notify_wishlist", "Wishlist price alerts"],
      ["store:epic_free", "Epic free games"],
    ]}>
      {([key, label]) => (
        <label class="toggle">
          <input type="checkbox"
            checked={key === "store:epic_free" ? store.settings()[key] === true : store.settings()[key] !== false}
            onChange={(e) => setStorePreference(key, e.currentTarget.checked)}
          />
          {label}
        </label>
      )}
    </For>
  );
}
