//! Steam store: featured lists and free-to-keep promotions.

use crate::{Price, Shelf, StoreId, StoreItem, StoreLink};
use serde::Deserialize;
use std::collections::HashSet;

const FEATURED: &str = "https://store.steampowered.com/api/featuredcategories?l=english";
/// Items with a 100% discount on some package (games, DLC, bundles alike).
const FREE_SEARCH: &str = "https://store.steampowered.com/search/results/?specials=1&maxprice=free&json=1&l=english";
const APP_DETAILS: &str = "https://store.steampowered.com/api/appdetails";
/// Candidates checked one by one; keeps a refresh to a handful of requests.
const MAX_FREE_CANDIDATES: usize = 12;

const SHELVES: [(&str, &str); 4] = [
    ("specials", "Specials"),
    ("new_releases", "New releases"),
    ("top_sellers", "Top sellers"),
    ("coming_soon", "Coming soon"),
];

#[derive(Deserialize)]
struct Featured {
    items: Vec<FeaturedItem>,
}

#[derive(Deserialize)]
struct FeaturedItem {
    id: u32,
    /// 0 = app; others are packages/bundles, which have no app page.
    #[serde(rename = "type")]
    kind: u8,
    name: String,
    #[serde(default)]
    discount_percent: u8,
    original_price: Option<i64>,
    final_price: Option<i64>,
    currency: Option<String>,
    large_capsule_image: Option<String>,
    header_image: Option<String>,
    discount_expiration: Option<i64>,
}

fn with_cc(url: &str, cc: Option<&str>) -> String {
    match cc {
        Some(cc) => format!("{url}&cc={cc}"),
        None => url.to_string(),
    }
}

pub(crate) async fn featured(http: &reqwest::Client, cc: Option<&str>) -> Result<Vec<Shelf>, String> {
    let body: serde_json::Value = get_json(http, &with_cc(FEATURED, cc)).await?;
    Ok(parse_featured(&body))
}

pub(crate) fn parse_featured(body: &serde_json::Value) -> Vec<Shelf> {
    SHELVES
        .iter()
        .filter_map(|(id, title)| {
            let list: Featured = serde_json::from_value(body.get(*id)?.clone()).ok()?;
            let mut seen = HashSet::new();
            let items = list
                .items
                .into_iter()
                .filter(|i| i.kind == 0 && seen.insert(i.id))
                .map(|i| StoreItem {
                    store: StoreId::Steam,
                    id: i.id.to_string(),
                    title: i.name,
                    link: StoreLink::SteamApp { appid: i.id },
                    image_url: i.large_capsule_image.or(i.header_image),
                    image: None,
                    price: i.currency.map(|currency| Price {
                        currency,
                        original: i.original_price.unwrap_or(0),
                        final_: i.final_price.unwrap_or(0),
                        discount_percent: i.discount_percent,
                        formatted_final: None,
                        formatted_original: None,
                    }),
                    free_from: None,
                    free_until: None,
                    discount_until: i.discount_expiration.filter(|_| i.discount_percent > 0),
                    details: None,
                })
                .collect();
            Some(Shelf { id: id.to_string(), title: title.to_string(), items })
        })
        .collect()
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    items: Vec<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    logo: String,
}

/// App ids from search results; the JSON has only names and image URLs,
/// and the id is the path segment after `/apps/`.
pub(crate) fn search_appids(body: &serde_json::Value) -> Vec<u32> {
    let Ok(search) = serde_json::from_value::<Search>(body.clone()) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    search
        .items
        .iter()
        .filter_map(|i| {
            let rest = i.logo.split("/apps/").nth(1)?;
            rest.split('/').next()?.parse::<u32>().ok()
        })
        .filter(|id| seen.insert(*id))
        .collect()
}

#[derive(Deserialize)]
struct Details {
    success: bool,
    data: Option<DetailsData>,
}

#[derive(Deserialize)]
struct DetailsData {
    #[serde(rename = "type")]
    kind: String,
    name: String,
    header_image: Option<String>,
    price_overview: Option<PriceOverview>,
}

#[derive(Deserialize)]
struct PriceOverview {
    currency: String,
    initial: i64,
    #[serde(rename = "final")]
    final_: i64,
    discount_percent: u8,
}

/// A game (not DLC) whose own price is discounted to zero: free to keep.
pub(crate) fn parse_free_details(appid: u32, body: &serde_json::Value) -> Option<StoreItem> {
    let d: Details = serde_json::from_value(body.get(appid.to_string())?.clone()).ok()?;
    let data = d.data.filter(|_| d.success)?;
    let p = data.price_overview?;
    if data.kind != "game" || p.final_ != 0 || p.initial <= 0 {
        return None;
    }
    Some(StoreItem {
        store: StoreId::Steam,
        id: appid.to_string(),
        title: data.name,
        link: StoreLink::SteamApp { appid },
        image_url: data.header_image,
        image: None,
        price: Some(Price {
            currency: p.currency,
            original: p.initial,
            final_: 0,
            discount_percent: p.discount_percent,
            formatted_final: None,
            formatted_original: None,
        }),
        free_from: None,
        free_until: None,
        discount_until: None,
        details: None,
    })
}

pub(crate) async fn free_games(http: &reqwest::Client, cc: Option<&str>) -> Result<Vec<StoreItem>, String> {
    let body = get_json(http, &with_cc(FREE_SEARCH, cc)).await?;
    let mut out = Vec::new();
    for appid in search_appids(&body).into_iter().take(MAX_FREE_CANDIDATES) {
        let url = with_cc(&format!("{APP_DETAILS}?appids={appid}&filters=basic,price_overview&l=english"), cc);
        match get_json(http, &url).await {
            Ok(body) => out.extend(parse_free_details(appid, &body)),
            Err(e) => tracing::debug!(appid, "steam appdetails failed: {e}"),
        }
    }
    Ok(out)
}

pub(crate) async fn get_json(http: &reqwest::Client, url: &str) -> Result<serde_json::Value, String> {
    let resp = http.get(url).send().await.map_err(|e| short_err(&e))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    resp.json().await.map_err(|e| format!("unexpected response: {e}"))
}

pub(crate) fn short_err(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "timed out".into()
    } else if e.is_connect() {
        "no connection".into()
    } else {
        e.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn featured_lists_keep_apps_once() {
        let body = json!({
            "specials": { "items": [
                { "id": 1086940, "type": 0, "name": "Baldur's Gate 3", "discount_percent": 35, "original_price": 259900,
                  "final_price": 168935, "currency": "PHP", "large_capsule_image": "https://x/capsule.jpg",
                  "discount_expiration": 1799085600 },
                { "id": 1086940, "type": 0, "name": "dupe", "currency": "PHP" },
                { "id": 55, "type": 1, "name": "A bundle", "currency": "PHP" }
            ]},
            "coming_soon": { "items": [ { "id": 3, "type": 0, "name": "Soon" } ] },
            "genres": {}
        });
        let shelves = parse_featured(&body);
        assert_eq!(shelves.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["specials", "coming_soon"]);
        let bg3 = &shelves[0].items[0];
        assert_eq!(shelves[0].items.len(), 1);
        assert_eq!(bg3.price.as_ref().unwrap().final_, 168935);
        assert_eq!(bg3.discount_until, Some(1799085600));
        assert!(shelves[1].items[0].price.is_none());
    }

    #[test]
    fn free_means_a_game_whose_own_price_is_zero() {
        let body = json!({ "items": [
            { "name": "a", "logo": "https://s/store_item_assets/steam/apps/24010/abc/capsule_sm_120.jpg?t=1" },
            { "name": "b", "logo": "https://s/steam/apps/222621/capsule_sm_120.jpg" },
            { "name": "dupe", "logo": "https://s/steam/apps/24010/capsule_sm_120.jpg" },
            { "name": "junk", "logo": "https://s/nothing.jpg" }
        ]});
        assert_eq!(search_appids(&body), [24010, 222621]);

        let price = |initial: i64, fin: i64| json!({ "currency": "USD", "initial": initial, "final": fin, "discount_percent": 100 });
        let details = |kind: &str, p: serde_json::Value| {
            json!({ "7": { "success": true, "data": {
            "type": kind, "name": "Game", "header_image": "https://x/h.jpg", "price_overview": p }}})
        };
        assert!(parse_free_details(7, &details("game", price(1999, 0))).is_some());
        assert!(parse_free_details(7, &details("game", price(91000, 18200))).is_none(), "only 80% off");
        assert!(parse_free_details(7, &details("dlc", price(499, 0))).is_none());
        assert!(parse_free_details(7, &details("game", json!(null))).is_none(), "free-to-play has no price");
    }
}
